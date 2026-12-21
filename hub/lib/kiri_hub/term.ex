defmodule KiriHub.Term do
  @moduledoc """
  One terminal of the desk (#192): a command on a pseudo-terminal, run by
  `kiri-hub pty` as a port (the BEAM has no pty of its own). Both ways the
  bytes go in frames of a 4-byte length (`{:packet, 4}`); to the program, a
  frame's first byte is 0 for what is typed and 1 for the size.

  It keeps the last `@keep` bytes the terminal showed, so that a page that
  comes later, or comes back, draws the screen as it is (`attach/2`); what
  comes next goes on `topic/2` as `{:term, id, {:out, bytes, at}}` (`at`:
  where it ends in all the terminal has shown, so that a page draws none
  twice), and
  `{:term, id, {:exit, code}}` when the command ends. A terminal outlives
  the pages: it ends when the desk closes it (the program's stdin closes,
  and it hangs up the command's session), or with the hub. A command that
  has ended stays as it last showed until then.

  `KIRI_HUB_PTY` names `kiri-hub` (kiri-hub sets it when it starts the hub);
  else the repository's `target/release/kiri-hub` (the hub's own kiri,
  when `mix phx.server` runs in hub/), else the one on PATH.
  """

  use GenServer, restart: :temporary

  @keep 400_000

  def start_link(opts) do
    GenServer.start_link(__MODULE__, opts, name: via(opts[:socket], opts[:id]))
  end

  def via(socket, id), do: {:via, Registry, {KiriHub.Kiri.Registry, {:term, socket, id}}}
  def topic(socket, id), do: "term:" <> socket <> <<0>> <> id

  @doc """
  Starts the terminal `id` of the kiri at `socket`: `argv` on a pty of
  `cols` × `rows` in `cwd` with `env` (`[{name, value or false}]`), and
  `type` typed into it at once (a line for the shell). `once`: the terminal
  ends with its command (a project's kiri, #195), instead of keeping its
  last screen.
  """
  def start(opts), do: DynamicSupervisor.start_child(KiriHub.Kiri.Sessions, {__MODULE__, opts})

  @doc "What the terminal has shown, where that ends, and whether its command runs: `{:ok, bytes, at, running?}`, or nil."
  def attach(socket, id) do
    GenServer.call(via(socket, id), :attach)
  catch
    :exit, _ -> nil
  end

  def input(socket, id, data) when is_binary(data), do: GenServer.cast(via(socket, id), {:input, data})

  def resize(socket, id, cols, rows) when cols in 1..1000 and rows in 1..1000,
    do: GenServer.cast(via(socket, id), {:resize, cols, rows})

  def resize(_, _, _, _), do: :ok

  def stop(socket, id) do
    GenServer.stop(via(socket, id))
  catch
    :exit, _ -> :ok
  end

  @doc """
  The environment of a terminal of the kiri at `socket`: its socket, and
  nothing of the hub's or of the terminal the hub was started in (a kiri
  started here must not think it is in Ghostty and split Ghostty's window).
  `KIRI_PLACE=desk`: the hooks of an agent started here tell kiri that its
  cell is the desk's, not the Ghostty grid's of the same name.
  """
  def env(socket) do
    [{"KIRI_SOCKET", socket}, {"TERM", "xterm-256color"}, {"COLORTERM", "truecolor"}, {"TERM_PROGRAM", "kiri-hub"}] ++
      [{"KIRI_PLACE", "desk"}] ++
      for k <- ~w(KIRI_HUB_SOCKET KIRI_HUB_PORT KIRI_HUB_ONCE KIRI_HUB_DIR KIRI_HUB_PTY KIRI_CELL KIRI_ROLE KIRI_AGENT
                  TERM_PROGRAM_VERSION GHOSTTY_RESOURCES_DIR GHOSTTY_BIN_DIR TERM_SESSION_ID MIX_ENV),
          do: {k, false}
  end

  @doc "The `kiri-hub` that runs the terminals."
  def program do
    built = Path.expand("../../../target/release/kiri-hub", __DIR__)

    System.get_env("KIRI_HUB_PTY") || if(File.exists?(built), do: built) || System.find_executable("kiri-hub") ||
      built
  end

  @impl true
  def init(opts) do
    {cols, rows} = {opts[:cols] || 100, opts[:rows] || 30}
    args = ["pty", "--cols", to_string(cols), "--rows", to_string(rows), "--" | opts[:argv]]
    env = for {k, v} <- opts[:env] || [], do: {String.to_charlist(k), v && String.to_charlist(v)}

    port =
      Port.open({:spawn_executable, program()}, [
        :binary,
        {:packet, 4},
        :exit_status,
        args: args,
        env: env,
        cd: opts[:cwd] || File.cwd!()
      ])

    if opts[:type], do: Port.command(port, [0, opts[:type]])
    s = %{port: port, id: opts[:id], socket: opts[:socket], out: [], size: 0, at: 0, running: true}
    {:ok, Map.put(s, :once, opts[:once] == true)}
  end

  @impl true
  def handle_call(:attach, _, s), do: {:reply, {:ok, IO.iodata_to_binary(s.out), s.at, s.running}, s}

  @impl true
  def handle_cast({:input, data}, %{running: true} = s) do
    Port.command(s.port, [0, data])
    {:noreply, s}
  end

  def handle_cast({:resize, cols, rows}, %{running: true} = s) do
    Port.command(s.port, <<1, cols::16, rows::16>>)
    {:noreply, s}
  end

  def handle_cast(_, s), do: {:noreply, s}

  @impl true
  def handle_info({port, {:data, data}}, %{port: port} = s) do
    s = %{s | at: s.at + byte_size(data)}
    Phoenix.PubSub.broadcast(KiriHub.PubSub, topic(s.socket, s.id), {:term, s.id, {:out, data, s.at}})
    {:noreply, keep(s, data)}
  end

  def handle_info({port, {:exit_status, code}}, %{port: port} = s) do
    Phoenix.PubSub.broadcast(KiriHub.PubSub, topic(s.socket, s.id), {:term, s.id, {:exit, code}})
    s = %{s | running: false}
    if s.once, do: {:stop, :normal, s}, else: {:noreply, s}
  end

  def handle_info(_, s), do: {:noreply, s}

  @impl true
  def terminate(_, %{port: port, running: true}) do
    # Its stdin closes: kiri-hub hangs up the command's session.
    Port.close(port)
  catch
    :error, _ -> :ok
  end

  def terminate(_, _), do: :ok

  # The last @keep bytes or so, from a line's start (not inside a sequence
  # of the terminal's, mostly).
  defp keep(s, data) do
    out = [s.out | data]
    size = s.size + byte_size(data)

    if size > @keep * 2 do
      bin = IO.iodata_to_binary(out)
      tail = binary_part(bin, size - @keep, @keep)

      tail =
        case :binary.match(tail, "\n") do
          {at, 1} -> binary_part(tail, at + 1, byte_size(tail) - at - 1)
          :nomatch -> tail
        end

      %{s | out: tail, size: byte_size(tail)}
    else
      %{s | out: out, size: size}
    end
  end
end

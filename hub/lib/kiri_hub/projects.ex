defmodule KiriHub.Projects do
  @moduledoc """
  The projects of the hub that follows every kiri (#195, #153): a project is
  a directory and the kiri working in it. `open/1` gives the kiri of a
  directory: one the hub follows there already (a kiri the person started
  in a terminal, in Ghostty, ...), else a new one, started here on a
  pseudo-terminal (`kiri --listen`, a `KiriHub.Term` of id `"kiri"`): kiri
  needs a terminal to listen, and this is how a person who works in the
  browser has one without opening a terminal. Its screen is the `K` panel
  of the project's desk (`KiriHub.Desk`).

  A kiri started here lives as long as the hub, or until it quits (`:q` in
  its panel, or `close/1`). `close/1` and the hub's `quit` (the tools'
  socket) never lose an edit: a kiri with unsaved buffers is not closed
  (`unsaved/0` says which). The directories opened here are remembered,
  the newest first, in `hub-projects.json` of kiri's state directory
  (`recent/0`).

  kiri is `KIRI_HUB_KIRI`, else the one next to the `kiri-hub` the hub runs
  (`KiriHub.Term.program/0`: installed together), else the repository's
  `target/release/kiri`, else the one on PATH.
  """

  use GenServer

  alias KiriHub.Kiri.{Conn, Finder, Session, Watcher}
  alias KiriHub.Term

  @recent 20

  def start_link(opts), do: GenServer.start_link(__MODULE__, opts, name: Keyword.get(opts, :name, __MODULE__))

  @doc """
  The kiri of `dir`: `{:ok, socket, started?}` once the hub follows it
  (a kiri started here: in a few seconds), or `{:error, why}`.
  """
  def open(dir, server \\ __MODULE__) do
    with {:ok, sock, started} <- GenServer.call(server, {:open, dir}, 15_000),
         :ok <- followed(sock, 15_000) do
      {:ok, sock, started}
    end
  catch
    :exit, _ -> {:error, "the hub has no projects (it follows one kiri only)"}
  end

  @doc "Whether the kiri of `socket` was started here."
  def owned?(socket, server \\ __MODULE__) do
    GenServer.whereis(server) != nil and GenServer.call(server, {:owned?, socket})
  end

  @doc "The directories opened here, the newest first."
  def recent(server \\ __MODULE__) do
    if GenServer.whereis(server), do: GenServer.call(server, :recent), else: []
  end

  @doc "Quits the kiri of `socket` started here, unless a buffer of it is unsaved: `:ok` or `{:error, why}`."
  def close(socket, server \\ __MODULE__), do: GenServer.call(server, {:close, socket}, 15_000)

  @doc "The kiri started here with unsaved buffers: `[%{socket, dir, files}]`."
  def unsaved(server \\ __MODULE__) do
    if GenServer.whereis(server), do: GenServer.call(server, :unsaved, 15_000), else: []
  end

  @doc "The kiri that runs the projects' kiri."
  def kiri do
    next = Path.join(Path.dirname(Term.program()), "kiri")
    built = Path.expand("../../../target/release/kiri", __DIR__)

    System.get_env("KIRI_HUB_KIRI") || Enum.find([next, built], &File.exists?/1) || System.find_executable("kiri") ||
      built
  end

  # The watcher follows the new kiri once it has left its session's file.
  defp followed(sock, left) do
    cond do
      Enum.any?(Watcher.sessions(watcher()), &(&1.socket == sock)) ->
        :ok

      left <= 0 ->
        {:error, "the hub did not find the kiri at #{sock}"}

      true ->
        Process.sleep(100)
        followed(sock, left - 100)
    end
  end

  defp watcher, do: KiriHubWeb.Pick.watcher()

  # Options (the tests'): `:file`, `:args` (more of kiri's: `--clean`),
  # `:env` (more of its environment: its state directory) and `:dir` (where
  # the sockets are).
  @impl true
  def init(opts) do
    # The kiri started here go with it (the hub's end; a test's).
    Process.flag(:trap_exit, true)
    sweep(opts[:dir] || Path.join(System.tmp_dir!(), "kiri"))
    file = opts[:file] || Path.join(Finder.state_dir(), "hub-projects.json")
    {:ok, %{file: file, recent: load(file), owned: %{}, n: 0, args: opts[:args] || [], env: opts[:env] || []}}
  end

  # The sockets a hub before left behind: of a hub no longer running (or of
  # this one's pid, used again), and nothing answers there. A kiri hung up
  # leaves its socket (a hub killed; one before its `terminate` quit them).
  defp sweep(dir) do
    me = System.pid()

    for name <- File.ls!(dir), [_, pid] <- [Regex.run(~r/^hub-(\d+)-\d+\.sock$/, name)] do
      path = Path.join(dir, name)
      if (pid == me or not alive?(pid)) and not Conn.answers?(path), do: File.rm(path)
    end
  rescue
    File.Error -> :ok
  end

  defp alive?(pid), do: match?({_, 0}, System.cmd("kill", ["-0", pid], stderr_to_stdout: true))

  defp load(file) do
    with {:ok, text} <- File.read(file), {:ok, %{"recent" => list}} when is_list(list) <- Jason.decode(text) do
      Enum.filter(list, &is_binary/1)
    else
      _ -> []
    end
  end

  defp save(s) do
    File.mkdir_p(Path.dirname(s.file))
    tmp = s.file <> ".tmp"
    with :ok <- File.write(tmp, Jason.encode!(%{recent: s.recent})), do: File.rename(tmp, s.file)
    s
  end

  @impl true
  def handle_call({:open, dir}, _, s) do
    dir = Finder.real(Path.expand(dir))

    cond do
      not File.dir?(dir) ->
        {:reply, {:error, "#{dir} is not a directory"}, s}

      sock = here(dir) ->
        {:reply, {:ok, sock, false}, remember(s, dir)}

      true ->
        start(s, dir)
    end
  end

  def handle_call({:owned?, socket}, _, s), do: {:reply, Map.has_key?(s.owned, socket), s}
  def handle_call(:recent, _, s), do: {:reply, s.recent, s}

  def handle_call(:unsaved, _, s) do
    list =
      for {sock, p} <- s.owned, files = unsaved_files(sock), files != [] do
        %{socket: sock, dir: p.dir, files: files}
      end

    {:reply, list, s}
  end

  def handle_call({:close, socket}, _, s) do
    cond do
      not Map.has_key?(s.owned, socket) ->
        {:reply, {:error, "only a kiri the hub started is closed here (quit the others where they run)"}, s}

      (files = unsaved_files(socket)) != [] ->
        {:reply, {:error, "unsaved: #{Enum.join(files, ", ")} (save them first, or quit with :qa! in its panel)"}, s}

      true ->
        {:reply, quit(socket), s}
    end
  end

  @impl true
  def handle_info({:DOWN, _, :process, pid, _}, s) do
    {:noreply, %{s | owned: Map.reject(s.owned, fn {_, p} -> p.pid == pid end)}}
  end

  def handle_info(_, s), do: {:noreply, s}

  @impl true
  def terminate(_, s) do
    # kiri's own `:qa!` (the hub's `quit` refused an unsaved buffer unless
    # forced): kiri removes its socket and its session's file. A terminal
    # closed first hangs it up, and they stay behind. The terminals of
    # those that did not go in 2 seconds are closed.
    Task.async_stream(s.owned, fn {sock, _} -> quit(sock, true) end, timeout: 2_000, on_timeout: :kill_task)
    |> Stream.run()

    gone(for({_, p} <- s.owned, do: p.pid), System.monotonic_time(:millisecond) + 2_000)
    for {sock, _} <- s.owned, do: Term.stop(sock, "kiri")
    :ok
  end

  defp gone([], _), do: :ok

  defp gone(pids, until) do
    receive do
      {:DOWN, _, :process, pid, _} -> gone(List.delete(pids, pid), until)
    after
      max(until - System.monotonic_time(:millisecond), 0) -> :ok
    end
  end

  # A kiri the hub follows in `dir` itself.
  defp here(dir) do
    Enum.find_value(Watcher.sessions(watcher()), fn i -> is_binary(i.cwd) and Finder.real(i.cwd) == dir and i.socket end)
  end

  defp remember(s, dir), do: save(%{s | recent: Enum.take([dir | List.delete(s.recent, dir)], @recent)})

  defp start(s, dir) do
    s = %{s | n: s.n + 1}
    sock = Path.join([System.tmp_dir!(), "kiri", "hub-#{System.pid()}-#{s.n}.sock"])
    File.mkdir_p(Path.dirname(sock))
    File.chmod(Path.dirname(sock), 0o700)

    # kiri's own socket is the one it makes; the tests' environment on top.
    env = Term.env(sock) |> List.keystore("KIRI_SOCKET", 0, {"KIRI_SOCKET", false})
    env = Enum.reduce(s.env, env, &List.keystore(&2, elem(&1, 0), 0, &1))

    opts = [
      socket: sock,
      id: "kiri",
      once: true,
      argv: [kiri() | s.args] ++ ["--listen", sock],
      cwd: dir,
      env: env
    ]

    with true <- byte_size(sock) < 100 || {:error, "the socket's path is too long: #{sock}"},
         {:ok, pid} <- Term.start(opts) do
      Process.monitor(pid)
      s = remember(%{s | owned: Map.put(s.owned, sock, %{dir: dir, pid: pid})}, dir)
      {:reply, {:ok, sock, true}, s}
    else
      {:error, e} when is_binary(e) -> {:reply, {:error, e}, s}
      {:error, e} -> {:reply, {:error, "kiri did not start: #{inspect(e)}"}, s}
    end
  end

  defp unsaved_files(sock) do
    case Session.call(Session.via(sock), "state") do
      {:ok, st} -> for %{"modified" => true} = b <- st["buffers"] || [], do: b["path"] || "[No Name]"
      _ -> []
    end
  catch
    :exit, _ -> []
  end

  # kiri's own `:qa` (it refuses an unsaved buffer, as a person's would);
  # `:qa!` when forced.
  defp quit(sock, force \\ false) do
    case Session.call(Session.via(sock), "quit", %{"force" => force}) do
      {:error, %{"message" => m}} -> {:error, m}
      _ -> :ok
    end
  catch
    :exit, _ -> :ok
  end
end

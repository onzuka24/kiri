defmodule KiriHub.Kiri.Resident do
  @moduledoc """
  One person's own connection to kiri, for writing from the browser
  (#146, #158). It says `hello` with the role `resident` (a person away
  from kiri's screen: not counted as an agent) and the person's name, and
  ends with its owner (the page).

  Only what the browser may do goes through it, each a function of its
  own: `edits` (always with `if_version`), `save`, `undo` and `redo`, and
  `toggle` of the fog's switches only (`switches/0`).
  There is no way to send anything else (`keys` or `ex` would run any
  command: `:!`).
  """

  use GenServer, restart: :temporary

  alias KiriHub.Kiri.Conn

  @handshake 5_000
  @switches ~w(deepfog fog fog-of-war)

  @doc "The switches of kiri's `:Toggles` (#43) the browser may turn: the deep fog, `:Fog`, `:FogOfWar`."
  def switches, do: @switches

  @doc "Connects to the kiri at `socket` as `name`, for `owner` (the connection ends when it does)."
  def start(socket, name, owner \\ self()) do
    DynamicSupervisor.start_child(KiriHub.Kiri.Sessions, {__MODULE__, socket: socket, name: name, owner: owner})
  end

  def start_link(opts), do: GenServer.start_link(__MODULE__, opts)

  @doc "kiri's `edits` on `path`, refused (409) if the buffer is no longer at `version`."
  def edits(pid, path, edits, version) when is_integer(version),
    do: call(pid, "edits", %{path: path, edits: edits, if_version: version})

  def save(pid, path), do: call(pid, "save", %{path: path})
  def undo(pid, path), do: call(pid, "undo", %{path: path})
  def redo(pid, path), do: call(pid, "redo", %{path: path})

  @doc "kiri's `toggle` of one of `switches/0`, turned `on` (true or false)."
  def toggle(pid, name, on) when name in @switches and is_boolean(on), do: call(pid, "toggle", %{name: name, on: on})

  defp call(pid, method, params) do
    GenServer.call(pid, {:call, method, params}, 15_000)
  catch
    :exit, _ -> {:error, %{"code" => 503, "message" => "the connection to kiri is closed"}}
  end

  @impl true
  def init(opts) do
    Process.monitor(Keyword.fetch!(opts, :owner))

    with {:ok, sock} <- Conn.open(Keyword.fetch!(opts, :socket), [:binary, active: false, packet: :raw]),
         :ok <- Conn.send_line(sock, %{id: 0, method: "hello", params: %{name: opts[:name], role: "resident"}}),
         {:ok, rest} <- hello(sock, "", System.monotonic_time(:millisecond) + @handshake) do
      :ok = :inet.setopts(sock, active: true)
      {:ok, %{sock: sock, buf: rest, n: 0, waiting: %{}}}
    else
      {:error, reason} -> {:stop, reason}
    end
  end

  defp hello(sock, buf, deadline) do
    with {:ok, data} <- :gen_tcp.recv(sock, 0, max(deadline - System.monotonic_time(:millisecond), 0)) do
      {lines, rest} = Conn.lines(buf <> data)

      case Enum.find_value(lines, &answer_to_hello/1) do
        nil -> hello(sock, rest, deadline)
        :ok -> {:ok, rest}
        error -> error
      end
    end
  end

  defp answer_to_hello(text) do
    case Jason.decode(text) do
      {:ok, %{"id" => 0, "error" => e}} -> {:error, {:refused, e}}
      {:ok, %{"id" => 0}} -> :ok
      _ -> nil
    end
  end

  @impl true
  def handle_call({:call, method, params}, from, s) do
    n = s.n + 1
    Conn.send_line(s.sock, %{id: n, method: method, params: params})
    {:noreply, %{s | n: n, waiting: Map.put(s.waiting, n, from)}}
  end

  @impl true
  def handle_info({:tcp, _, data}, s) do
    {lines, rest} = Conn.lines(s.buf <> data)
    {:noreply, Enum.reduce(lines, %{s | buf: rest}, &line/2)}
  end

  def handle_info({closed, _}, s) when closed in [:tcp_closed, :tcp_error] do
    closed = {:error, %{"code" => 503, "message" => "kiri closed the session"}}
    for {_, from} <- s.waiting, do: GenServer.reply(from, closed)
    {:stop, :normal, s}
  end

  def handle_info({:DOWN, _, :process, _, _}, s), do: {:stop, :normal, s}

  defp line(text, s) do
    case Jason.decode(text) do
      {:ok, %{"id" => id} = msg} when is_map_key(s.waiting, id) ->
        {from, waiting} = Map.pop(s.waiting, id)
        GenServer.reply(from, if(msg["error"], do: {:error, msg["error"]}, else: {:ok, msg["result"]}))
        %{s | waiting: waiting}

      _ ->
        s
    end
  end
end

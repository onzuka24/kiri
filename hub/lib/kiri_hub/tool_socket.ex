defmodule KiriHub.ToolSocket do
  @moduledoc """
  The hub's door for the tools outside it (#148): a Unix socket of JSON
  lines, like kiri's own, so that a tool written with Python's standard
  library can use it. A tool reads through the hub instead of a connection
  of its own to kiri, so kiri has one connection and one fog report every
  2 seconds, however many tools listen.

  - `subscribe` (`socket`: the session; by default the one the hub follows):
    the answer is what there is now (`state`, `agents`, `fog`), then the
    notifications `changed` (kiri's state), `saved` (`path`), `fog`,
    `agents_changed` (`agents`), `toggled` and `gone`, each with `socket`
  - `sessions`: the sessions the hub follows, and the current one (the one
    a request naming none goes to); `info` has each one's `socket`, `key`
    (the pages' `?s=`), `cwd` and `started` (#153)
  - `url`: the window's URL with the key of the person at this machine,
    the port, and the session followed now: how `kiri-hub` opens
    the window of a hub already running (#182; the key is written nowhere).
    `page` `/all` gives the page of every kiri instead (#195)
  - `project` (`dir`, #195): the kiri of a directory, started on a
    pseudo-terminal when the hub follows none there (`KiriHub.Projects`);
    answers its desk's URL (`url`), `socket` and `started`
  - `desk` (`socket`): the URL of the desk of a kiri the hub follows (`:Hub`
    in a kiri opens it there when this hub runs)
  - `here`: the kiri of the task manager's current step's project (#251):
    its `socket` and `cwd`, and the `project` (`State.project_of/2`, as the
    person's operations go). `kiri-hub pair` from the page of every kiri
    goes to it. 404 when no step is current, its task has no project, or no
    kiri works there
  - `quit` (`force`): stops the hub, unless a kiri it started has unsaved
    buffers (409, with `unsaved`); `force` stops it anyway
  - `invite` (`name`, `write`: false by default), `invites`, `revoke`
    (`name`): the keys of the people who may open the pages from another
    machine (#154, `KiriHub.Invites`). Only this machine's user reaches
    this socket, so this is where keys are given.
  - the requests that only read (`@relayed`, as `lookout_may` in kiri's
    `server.rs`): passed on to kiri, and its answer back. Anything else is
    refused (403): whoever reaches kiri's socket can run anything with `:!`.

  The socket is `$TMPDIR/kiri/hub.sock` (next to kiri's own sockets, in a
  directory only its user can enter), or `:path` (`KIRI_HUB_SOCKET`).
  """

  use GenServer

  alias KiriHub.Kiri.Conn

  def start_link(opts), do: GenServer.start_link(__MODULE__, opts, name: Keyword.get(opts, :name, __MODULE__))

  def default_path, do: Path.join([System.tmp_dir!(), "kiri", "hub.sock"])

  @impl true
  def init(opts) do
    Process.flag(:trap_exit, true)
    path = opts[:path] || default_path()
    watcher = opts[:watcher] || KiriHub.Kiri.Watcher

    with :ok <- prepare(path),
         {:ok, listen} <- :gen_tcp.listen(0, [:binary, ifaddr: {:local, path}, active: false, packet: :raw]),
         {:ok, %File.Stat{inode: inode}} <- File.stat(path) do
      acceptor = spawn_link(fn -> accept(listen, watcher) end)
      {:ok, %{path: path, listen: listen, inode: inode, acceptor: acceptor}}
    else
      {:error, reason} -> {:stop, {:tool_socket, path, reason}}
    end
  end

  @impl true
  def terminate(_reason, s) do
    :gen_tcp.close(s.listen)
    # Removed only while it is still the hub's (#110: another hub may have
    # taken the path since).
    with {:ok, %File.Stat{inode: inode}} when inode == s.inode <- File.stat(s.path), do: File.rm(s.path)
  end

  defp prepare(path) do
    dir = Path.dirname(path)

    cond do
      byte_size(path) >= 100 ->
        {:error, :path_too_long}

      File.mkdir_p(dir) != :ok or File.chmod(dir, 0o700) != :ok ->
        {:error, {:not_private, dir}}

      Conn.answers?(path) ->
        {:error, :another_hub_listens}

      true ->
        case File.lstat(path) do
          {:ok, %File.Stat{type: :other}} -> File.rm(path)
          {:ok, _} -> {:error, :not_a_socket}
          {:error, :enoent} -> :ok
          error -> error
        end
    end
  end

  defp accept(listen, watcher) do
    case :gen_tcp.accept(listen) do
      {:ok, sock} ->
        {:ok, pid} = GenServer.start(KiriHub.ToolSocket.Client, {sock, watcher})
        :ok = :gen_tcp.controlling_process(sock, pid)
        send(pid, :go)
        accept(listen, watcher)

      {:error, :closed} ->
        :ok
    end
  end
end

defmodule KiriHub.ToolSocket.Client do
  @moduledoc false
  # One tool connected to the hub's socket.

  use GenServer, restart: :temporary

  alias KiriHub.Kiri.{Conn, Session, Watcher}

  @relayed ~w(state get_lines get_text search registers help agents toggles lsp_diagnostics lsp_request lsp_result)
  @fog_flags ~w(enter clear join leave)

  @impl true
  def init({sock, watcher}), do: {:ok, %{sock: sock, watcher: watcher, buf: "", topics: MapSet.new()}}

  @impl true
  def handle_info(:go, s) do
    :ok = :inet.setopts(s.sock, active: true)
    {:noreply, s}
  end

  def handle_info({:tcp, _, data}, s) do
    {lines, rest} = Conn.lines(s.buf <> data)
    {:noreply, Enum.reduce(lines, %{s | buf: rest}, &line/2)}
  end

  def handle_info({closed, _}, s) when closed in [:tcp_closed, :tcp_error], do: {:stop, :normal, s}

  def handle_info({:kiri, socket, event}, s) do
    {method, params} = notification(event)
    Conn.send_line(s.sock, %{method: method, params: Map.put(params, "socket", socket)})
    {:noreply, s}
  end

  defp notification({:changed, st}), do: {"changed", st}
  defp notification({:saved, path}), do: {"saved", %{"path" => path}}
  defp notification({:fog, fog}), do: {"fog", fog}
  defp notification({:agents, agents}), do: {"agents_changed", %{"agents" => agents}}
  defp notification({:toggled, params}), do: {"toggled", params}
  defp notification({:notice, method, params}), do: {method, params}
  defp notification(:gone), do: {"gone", %{}}

  defp line(text, s) do
    case Jason.decode(text) do
      {:ok, %{"method" => m} = msg} when is_binary(m) ->
        {answer, s} = handle(m, msg["params"] || %{}, s)
        if Map.has_key?(msg, "id"), do: Conn.send_line(s.sock, Map.put(answer, :id, msg["id"]))
        s

      _ ->
        Conn.send_line(s.sock, %{id: nil, error: %{code: 400, message: "not a JSON request"}})
        s
    end
  end

  defp handle("sessions", _params, s) do
    # The sessions are the keys that are sockets' paths; the registry also
    # holds the views' `{:view, socket}` and the docs' `{:doc, socket, path}`.
    sessions = Registry.select(KiriHub.Kiri.Registry, [{{:"$1", :_, :_}, [{:is_binary, :"$1"}], [:"$1"]}])
    info = Watcher.sessions(s.watcher)
    {%{result: %{sessions: sessions, current: Watcher.current(s.watcher), info: info}}, s}
  end

  defp handle("invite", params, s) do
    case KiriHub.Invites.create(params["name"], params["write"] == true) do
      {:ok, key} ->
        {%{
           result: %{
             name: params["name"],
             write: params["write"] == true,
             token: key,
             url: KiriHub.url(key),
             port: KiriHub.port()
           }
         }, s}

      {:error, m} ->
        {%{error: %{code: 400, message: m}}, s}
    end
  end

  defp handle("url", params, s) do
    url = if params["page"] == "/all", do: KiriHub.page_url("/all"), else: KiriHub.url()
    {%{result: %{url: url, port: KiriHub.port(), socket: Watcher.current(s.watcher)}}, s}
  end

  defp handle("project", %{"dir" => dir}, s) when is_binary(dir) do
    case KiriHub.Projects.open(dir) do
      {:ok, sock, started} -> {%{result: %{url: KiriHub.page_url("/desk", sock), socket: sock, started: started}}, s}
      {:error, m} -> {%{error: %{code: 400, message: m}}, s}
    end
  end

  defp handle("desk", %{"socket" => sock}, s) when is_binary(sock) do
    real = KiriHub.Kiri.Finder.real(sock)

    case Enum.find(Watcher.sessions(s.watcher), &(KiriHub.Kiri.Finder.real(&1.socket) == real)) do
      nil -> {%{error: %{code: 404, message: "the hub does not follow the kiri at #{sock}"}}, s}
      i -> {%{result: %{url: KiriHub.page_url("/desk", i.socket), socket: i.socket}}, s}
    end
  end

  defp handle("here", _, s) do
    case here_kiri(s.watcher) do
      {:ok, i, project} -> {%{result: %{socket: i.socket, cwd: i.cwd, project: project}}, s}
      {:error, m} -> {%{error: %{code: 404, message: m}}, s}
    end
  end

  defp handle("quit", params, s) do
    case KiriHub.quit(params["force"] == true) do
      {:unsaved, unsaved} ->
        message = "unsaved in the kiri the hub started: #{Enum.join(unsaved, ", ")}"
        {%{error: %{code: 409, message: message, data: %{unsaved: unsaved}}}, s}

      :ok ->
        {%{result: %{}}, s}
    end
  end

  defp handle("invites", _params, s), do: {%{result: %{invites: KiriHub.Invites.list()}}, s}

  defp handle("revoke", params, s) do
    case KiriHub.Invites.revoke(params["name"]) do
      :ok -> {%{result: %{}}, s}
      {:error, m} -> {%{error: %{code: 400, message: m}}, s}
    end
  end

  defp handle("subscribe", params, s) do
    with {:ok, socket} <- session(params, s) do
      unless MapSet.member?(s.topics, socket), do: Phoenix.PubSub.subscribe(KiriHub.PubSub, Session.topic(socket))
      snap = Session.snapshot(Session.via(socket))
      {%{result: Map.put(snap, :socket, socket)}, %{s | topics: MapSet.put(s.topics, socket)}}
    else
      error -> {error, s}
    end
  end

  defp handle(method, params, s) do
    if relayed?(method, params) do
      with {:ok, socket} <- session(params, s) do
        case relay(socket, method, Map.delete(params, "socket")) do
          {:ok, result} -> {%{result: result}, s}
          {:error, error} -> {%{error: error}, s}
        end
      else
        error -> {error, s}
      end
    else
      {%{error: %{code: 403, message: "#{method} is not passed on through the hub: it passes on only what reads"}}, s}
    end
  end

  defp relayed?("fog", params), do: not Enum.any?(@fog_flags, &(params[&1] == true))
  defp relayed?(method, _params), do: method in @relayed

  defp here_kiri(watcher) do
    alias KiriHub.Tasks.State
    st = KiriHub.Tasks.view().state

    case State.current(st) do
      nil ->
        {:error, "no step is current in the task manager"}

      %{task: %{project: nil} = task} ->
        {:error, "the task #{task.title} has no project"}

      %{task: %{project: project}} ->
        case Enum.find(Watcher.sessions(watcher), &(State.project_of(st, &1.cwd) == project)) do
          nil -> {:error, "no kiri works in #{project}: open it from the task manager"}
          i -> {:ok, i, project}
        end
    end
  catch
    :exit, _ -> {:error, "the hub has no task manager"}
  end

  defp relay(socket, method, params) do
    Session.call(Session.via(socket), method, params)
  catch
    :exit, _ -> {:error, %{code: 503, message: "kiri closed the session"}}
  end

  defp session(params, s) do
    socket = params["socket"] || Watcher.current(s.watcher)

    if is_binary(socket) and Registry.lookup(KiriHub.Kiri.Registry, socket) != [] do
      {:ok, socket}
    else
      %{error: %{code: 404, message: "no kiri session: start one with --listen (or :Listen)"}}
    end
  end
end

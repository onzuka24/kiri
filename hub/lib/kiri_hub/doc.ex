defmodule KiriHub.Doc do
  @moduledoc """
  The one true copy of a buffer edited from the browser (#146, #158): its
  text, and the list of updates that made it, as `@codemirror/collab`
  keeps them (each `%{"clientID" => id, "changes" => change set}`; the
  version is how many there are). There is one per file being edited, for
  as long as a page edits it.

  Both sides go into the one list, in the order they happen:

  - kiri's changes (agents, the person at kiri's screen): `changed` says
    the buffer's version moved, so it is read again (`get_text`), compared
    with the copy (the common head and tail kept, `KiriHub.Doc.Text.diff/2`)
    and added as one update of the client `"kiri"`
  - the browser's (`push/6`): taken only at the newest version, and sent
    to kiri as one `edits` with `if_version`, through the person's own
    connection (`KiriHub.Kiri.Resident`): one undo step. If kiri changed
    meanwhile (409), kiri's change goes in first and the browser's is
    refused; the browser rebases it on that and sends it again

  So neither the browser's typing nor an agent's edit is lost, and the
  list is one: what every page receives (`topic/2`, as
  `{:doc, path, event}`):

  - `{:updates, from, updates}`: the updates from version `from` on
  - `{:meta, %{modified: bool}}`: saved, or changed since
  - `{:fog_lines, lines}`: in a deep fog, the lines (from 0) changed since
    it came, from kiri's diff of the file (`fog` with `path`), asked again
    when the session says the fog changed; `[]` with no fog
  - `:gone`: kiri ended, or the doc did (the page reloads it)
  """

  use GenServer, restart: :temporary

  alias KiriHub.Doc.Text
  alias KiriHub.Kiri.{Resident, Session}

  defstruct [
    :socket,
    :path,
    :session,
    :cwd,
    :text,
    :kiri_version,
    modified: false,
    updates: [],
    count: 0,
    pages: %{},
    fog_lines: []
  ]

  def via(socket, path), do: {:via, Registry, {KiriHub.Kiri.Registry, {:doc, socket, path}}}
  def topic(socket, path), do: "doc:" <> socket <> <<0>> <> path

  @doc """
  The calling page edits `path` (absolute) of the kiri at `socket`:
  `{:ok, %{text, version, modified}}`, or `{:error, reason}`. Subscribe to
  `topic/2` before.
  """
  def join(socket, path) do
    with {:ok, pid} <- ensure(socket, path) do
      GenServer.call(pid, {:join, self()}, 15_000)
    end
  catch
    :exit, reason -> {:error, reason}
  end

  @doc """
  The browser's `updates` at `version`, with `changes` (the same changes
  composed into one change set, from the text at `version`): `:ok`,
  `{:error, :stale}` (not at the newest version, or kiri changed meanwhile:
  the browser gets the updates it lacks and sends again) or
  `{:error, message}`. Sent to kiri through `resident`.
  """
  def push(socket, path, version, updates, changes, resident) do
    GenServer.call(via(socket, path), {:push, version, updates, changes, resident}, 30_000)
  catch
    :exit, _ -> {:error, "the document is closed"}
  end

  defp ensure(socket, path) do
    case DynamicSupervisor.start_child(KiriHub.Kiri.Sessions, {__MODULE__, socket: socket, path: path}) do
      {:ok, pid} -> {:ok, pid}
      {:error, {:already_started, pid}} -> {:ok, pid}
      {:error, {:kiri, e}} -> {:error, e["message"] || inspect(e)}
      {:error, reason} -> {:error, reason}
      :ignore -> {:error, "no kiri session"}
    end
  end

  def start_link(opts) do
    {socket, path} = {Keyword.fetch!(opts, :socket), Keyword.fetch!(opts, :path)}
    GenServer.start_link(__MODULE__, {socket, path}, name: via(socket, path))
  end

  @impl true
  def init({socket, path}) do
    case Registry.lookup(KiriHub.Kiri.Registry, socket) do
      [{session, _}] ->
        Process.monitor(session)
        Phoenix.PubSub.subscribe(KiriHub.PubSub, Session.topic(socket))
        snap = Session.snapshot(session)
        st = snap.state
        s = %__MODULE__{socket: socket, path: path, session: session, cwd: st["cwd"] || File.cwd!()}

        case Session.call(session, "get_text", %{path: path}) do
          {:ok, got} ->
            s = %{s | text: got["text"], kiri_version: got["version"], modified: modified(s, st) || false}
            {:ok, fog_lines(s, snap.fog)}

          {:error, e} ->
            {:stop, {:kiri, e}}
        end

      [] ->
        :ignore
    end
  end

  @impl true
  def handle_call({:join, page}, _from, s) do
    s = %{s | pages: Map.put_new_lazy(s.pages, page, fn -> Process.monitor(page) end)}
    {:reply, {:ok, %{text: s.text, version: s.count, modified: s.modified, fog_lines: s.fog_lines}}, s}
  end

  def handle_call({:push, version, _, _, _}, _from, %{count: count} = s) when version != count,
    do: {:reply, {:error, :stale}, s}

  def handle_call({:push, _, updates, changes, resident}, _from, s) do
    with {:ok, updates} <- valid(updates),
         {:ok, text} <- in_turn(s.text, updates),
         {:ok, ^text} <- Text.apply(s.text, changes),
         {:ok, edits} <- Text.edits(s.text, changes) do
      send_edits(s, edits, text, updates, resident)
    else
      _ -> {:reply, {:error, "the changes do not fit the document"}, s}
    end
  end

  defp send_edits(s, [], text, updates, _resident), do: {:reply, :ok, add(%{s | text: text}, updates)}

  defp send_edits(s, edits, text, updates, resident) do
    case Resident.edits(resident, s.path, edits, s.kiri_version) do
      {:ok, got} ->
        s = %{s | text: text, kiri_version: got["version"]}
        {:reply, :ok, s |> add(updates) |> set_modified(got["modified"])}

      # kiri changed since: its change first; the browser rebases on it.
      {:error, %{"code" => 409}} ->
        {:reply, {:error, :stale}, read_again(s)}

      {:error, e} ->
        {:reply, {:error, e["message"] || "kiri refused the change"}, s}
    end
  end

  defp valid(updates) when is_list(updates) and updates != [] do
    if Enum.all?(updates, &match?(%{"clientID" => id, "changes" => c} when is_binary(id) and is_list(c), &1)),
      do: {:ok, Enum.map(updates, &Map.take(&1, ["clientID", "changes"]))},
      else: :error
  end

  defp valid(_), do: :error

  defp in_turn(text, updates) do
    Enum.reduce_while(updates, {:ok, text}, fn u, {:ok, t} ->
      case Text.apply(t, u["changes"]) do
        {:ok, t} -> {:cont, {:ok, t}}
        :error -> {:halt, :error}
      end
    end)
  end

  @impl true
  def handle_info({:kiri, _, {:changed, st}}, s) do
    s = if version(s, st) not in [nil, s.kiri_version], do: read_again(s), else: s
    {:noreply, set_modified(s, modified(s, st))}
  end

  def handle_info({:kiri, _, {:saved, path}}, s) do
    {:noreply, if(Path.expand(path, s.cwd) == s.path, do: set_modified(s, false), else: s)}
  end

  def handle_info({:kiri, _, {:fog, fog}}, s) do
    lines = s.fog_lines
    s = fog_lines(s, fog)
    if s.fog_lines != lines, do: publish(s, {:fog_lines, s.fog_lines})
    {:noreply, s}
  end

  def handle_info({:kiri, _, :gone}, s), do: gone(s)
  def handle_info({:kiri, _, _}, s), do: {:noreply, s}
  def handle_info({:DOWN, _, :process, pid, _}, %{session: pid} = s), do: gone(s)

  def handle_info({:DOWN, _, :process, pid, _}, s) do
    s = %{s | pages: Map.delete(s.pages, pid)}
    if s.pages == %{}, do: {:stop, :normal, s}, else: {:noreply, s}
  end

  defp gone(s) do
    publish(s, :gone)
    {:stop, :normal, s}
  end

  # kiri's text now, as one update of "kiri" if it differs from the copy.
  defp read_again(s) do
    case Session.call(s.session, "get_text", %{path: s.path}) do
      {:ok, got} ->
        s = %{s | kiri_version: got["version"]}

        case Text.diff(s.text, got["text"]) do
          nil -> s
          changes -> add(%{s | text: got["text"]}, [%{"clientID" => "kiri", "changes" => changes}])
        end

      _ ->
        s
    end
  end

  # The lines of the file changed in the deep fog, from kiri's diff of it.
  defp fog_lines(s, %{"deepfog" => true}) do
    case Session.call(s.session, "fog", %{path: s.path}) do
      {:ok, %{"diff" => diff}} when is_binary(diff) -> %{s | fog_lines: Text.changed_lines(diff)}
      _ -> %{s | fog_lines: []}
    end
  end

  defp fog_lines(s, _), do: %{s | fog_lines: []}

  defp add(s, updates) do
    publish(s, {:updates, s.count, updates})
    %{s | updates: Enum.reverse(updates, s.updates), count: s.count + length(updates)}
  end

  defp set_modified(s, nil), do: s
  defp set_modified(%{modified: m} = s, m), do: s

  defp set_modified(s, m) do
    publish(s, {:meta, %{modified: m}})
    %{s | modified: m}
  end

  defp buffer(s, st) do
    Enum.find(st["buffers"] || [], &(is_binary(&1["path"]) and Path.expand(&1["path"], s.cwd) == s.path))
  end

  defp version(s, st), do: buffer(s, st)["version"]
  defp modified(s, st), do: buffer(s, st)["modified"]

  defp publish(s, event), do: Phoenix.PubSub.broadcast(KiriHub.PubSub, topic(s.socket, s.path), {:doc, s.path, event})
end

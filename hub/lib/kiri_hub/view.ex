defmodule KiriHub.View do
  @moduledoc """
  What the window (#149, `KiriHubWeb.ViewLive`) shows of one kiri, made
  once for every page that shows it: the buffers' lines, when each line
  last changed, the diff since the last save, the Mermaid sources, the
  agents and the deep fog. It follows the session's `KiriHub.Kiri.Session`
  (no connection of its own to kiri) and hands out on `topic(socket)`, as
  `{:view, socket, event}`:

  - `{:files, now, order, records}`: the files in kiri's order, and the
    records of those that changed (`record/2`)
  - `{:agents, agents}`, `{:fog, fog}`
  - for the fog's pages (#173, `watch/1`): `{:windows, windows}` (what
    kiri's windows show: the file, top line, height, cursor line) and
    `{:fog_lines, lines, since}` (in a deep fog, the lines of each file
    changed since it came, and when it came, if the view saw it come)
  - `:gone` when the session ends; the process ends then

  A buffer is read again (`get_text`) only when its version moved. The
  base of the diff is what was last saved: the file on disk when the view
  first sees the buffer modified, the buffer itself when it is not, and
  again each time it comes back unmodified (a save). This is what
  `tools/kiri_view.py` did.

  It starts with the first page (`join/1`) and ends 30 seconds after the
  last one leaves, so with no page open it costs kiri nothing. The
  windows (kiri says nothing when a window scrolls: asked every second)
  and the deep fog's lines (a diff of each changed file) are made only
  while a fog's page watches (`watch/1`).
  """

  alias KiriHub.Doc.Text

  use GenServer, restart: :temporary

  alias KiriHub.Kiri.Session
  alias KiriHub.View.Diff

  @fade 30_000
  @shape_max 120
  @linger 30_000
  @poll 1_000

  defmodule File do
    @moduledoc false
    defstruct [:path, :shown, :version, :base, :record, modified: false, lines: [], heat: []]
  end

  def start_link(opts) do
    socket = Keyword.fetch!(opts, :socket)
    GenServer.start_link(__MODULE__, socket, name: via(socket))
  end

  def via(socket), do: {:via, Registry, {KiriHub.Kiri.Registry, {:view, socket}}}
  def topic(socket), do: "view:" <> socket

  @doc "How long a changed line stays lit, in milliseconds."
  def fade, do: @fade

  @doc """
  The calling page shows the kiri of `socket`: starts the view if need be
  and answers what there is now (`%{now, cwd, order, files, agents, fog}`),
  or nil when that kiri is gone. Subscribe to `topic/1` before joining.
  """
  def join(socket) do
    with {:ok, pid} <- ensure(socket) do
      GenServer.call(pid, {:join, self()}, 15_000)
    else
      _ -> nil
    end
  catch
    :exit, _ -> nil
  end

  @doc """
  The calling page (the fog's, #173) wants the windows and the deep fog's
  lines as well (`{:windows, _}`, `{:fog_lines, _, _}`); answers them now
  (`%{windows, fog_lines, fog_since}`). Join first.
  """
  def watch(socket) do
    GenServer.call(via(socket), {:watch, self()}, 15_000)
  catch
    :exit, _ -> nil
  end

  defp ensure(socket) do
    case DynamicSupervisor.start_child(KiriHub.Kiri.Sessions, {__MODULE__, socket: socket}) do
      {:ok, pid} -> {:ok, pid}
      {:error, {:already_started, pid}} -> {:ok, pid}
      error -> error
    end
  end

  @impl true
  def init(socket) do
    case Registry.lookup(KiriHub.Kiri.Registry, socket) do
      [{session, _}] ->
        Process.monitor(session)
        Phoenix.PubSub.subscribe(KiriHub.PubSub, Session.topic(socket))
        snap = Session.snapshot(session)

        s = %{
          socket: socket,
          session: session,
          cwd: snap.state["cwd"] || Elixir.File.cwd!(),
          files: %{},
          order: [],
          agents: snap.agents,
          fog: snap.fog,
          pages: %{},
          linger: nil,
          watchers: MapSet.new(),
          poll: nil,
          windows: [],
          fog_lines: %{},
          fog_since: nil
        }

        {:ok, s |> refresh(snap.state) |> elem(0) |> wait()}

      [] ->
        :ignore
    end
  end

  @impl true
  def handle_call({:join, page}, _from, s) do
    s = %{s | pages: Map.put_new_lazy(s.pages, page, fn -> Process.monitor(page) end)}
    if s.linger, do: Process.cancel_timer(s.linger)
    s = %{s | linger: nil}
    {:reply, snapshot(s), s}
  end

  def handle_call({:watch, page}, _from, s) do
    s = %{s | pages: Map.put_new_lazy(s.pages, page, fn -> Process.monitor(page) end)}
    first = MapSet.size(s.watchers) == 0
    s = %{s | watchers: MapSet.put(s.watchers, page)}
    s = if first, do: s |> ask_windows() |> make_fog_lines() |> schedule_poll(), else: s
    {:reply, %{windows: s.windows, fog_lines: s.fog_lines, fog_since: s.fog_since}, s}
  end

  @impl true
  def handle_info({:kiri, _, {:changed, st}}, s), do: {:noreply, s |> publish_files(st) |> windows(st)}

  def handle_info(:poll, s) do
    s = %{s | poll: nil}
    {:noreply, if(MapSet.size(s.watchers) > 0, do: s |> ask_windows() |> schedule_poll(), else: s)}
  end

  # A save moves no version: the session found it in kiri's state.
  def handle_info({:kiri, _, {:saved, _}}, s), do: {:noreply, publish_files(s, Session.snapshot(s.session).state)}

  def handle_info({:kiri, _, {:agents, agents}}, s) do
    publish(s, {:agents, agents})
    {:noreply, %{s | agents: agents}}
  end

  def handle_info({:kiri, _, {:fog, fog}}, s) do
    publish(s, {:fog, fog})
    was = s.fog["deepfog"] == true

    since =
      case {was, fog["deepfog"] == true} do
        {false, true} -> now()
        {_, true} -> s.fog_since
        _ -> nil
      end

    s = %{s | fog: fog, fog_since: since}
    {:noreply, if(MapSet.size(s.watchers) > 0, do: make_fog_lines(s), else: s)}
  end

  def handle_info({:kiri, _, :gone}, s), do: gone(s)
  def handle_info({:kiri, _, _}, s), do: {:noreply, s}
  def handle_info({:DOWN, _, :process, pid, _}, %{session: pid} = s), do: gone(s)

  def handle_info({:DOWN, _, :process, pid, _}, s) do
    {:noreply, wait(%{s | pages: Map.delete(s.pages, pid), watchers: MapSet.delete(s.watchers, pid)})}
  end

  def handle_info(:linger, %{pages: pages} = s) when map_size(pages) == 0, do: {:stop, :normal, s}
  def handle_info(:linger, s), do: {:noreply, %{s | linger: nil}}

  defp gone(s) do
    publish(s, :gone)
    {:stop, :normal, s}
  end

  # With no page left, end after a while (a page that reloads comes back).
  defp wait(%{pages: pages, linger: nil} = s) when map_size(pages) == 0,
    do: %{s | linger: Process.send_after(self(), :linger, @linger)}

  defp wait(s), do: s

  defp schedule_poll(%{poll: nil} = s), do: %{s | poll: Process.send_after(self(), :poll, @poll)}
  defp schedule_poll(s), do: s

  defp ask_windows(s) do
    case Session.call(s.session, "state", %{}) do
      {:ok, st} -> windows(s, st)
      _ -> s
    end
  end

  # What kiri's windows (of the tab page shown) show, when it changed.
  defp windows(s, st) do
    case window_list(s.cwd, st) do
      same when same == s.windows ->
        s

      list ->
        if MapSet.size(s.watchers) > 0, do: publish(s, {:windows, list})
        %{s | windows: list}
    end
  end

  @doc false
  def window_list(cwd, st) do
    bufs = st["buffers"] || []

    for w <- st["windows"] || [],
        b = Enum.at(bufs, w["buffer"] || -1),
        is_map(b) and is_binary(b["path"]) do
      %{
        path: shown(cwd, b["path"]),
        top: w["top"] || 0,
        height: w["height"] || 0,
        cursor: get_in(w, ["cursor", "line"]) || 0,
        current: w["id"] == st["window"]
      }
    end
  end

  # In a deep fog, the lines (from 0) of each changed file changed since it
  # came, from kiri's diff of the file (one request a file).
  defp make_fog_lines(s) do
    lines =
      if s.fog["deepfog"] do
        for f <- s.fog["files"] || [], is_binary(f["path"]), into: %{} do
          case Session.call(s.session, "fog", %{path: f["path"]}) do
            {:ok, %{"diff" => diff}} when is_binary(diff) -> {shown(s.cwd, f["path"]), Text.changed_lines(diff)}
            _ -> {shown(s.cwd, f["path"]), []}
          end
        end
      else
        %{}
      end

    if lines != s.fog_lines, do: publish(s, {:fog_lines, lines, s.fog_since})
    %{s | fog_lines: lines}
  end

  defp snapshot(s) do
    now = now()

    %{
      now: now,
      cwd: s.cwd,
      order: Enum.map(s.order, &s.files[&1].shown),
      files: Enum.map(s.order, &record(s.files[&1], now)),
      agents: s.agents,
      fog: s.fog
    }
  end

  defp publish_files(s, st) do
    case refresh(s, st) do
      {s, [], false} ->
        s

      {s, changed, _} ->
        now = now()
        publish(s, {:files, now, Enum.map(s.order, &s.files[&1].shown), Enum.map(changed, &record(&1, now))})
        s
    end
  end

  # `st` is kiri's state: read again the buffers whose version moved.
  # Answers the new state, the files that changed, and whether the order did.
  defp refresh(s, st) do
    now = now()
    bufs = Enum.filter(st["buffers"] || [], &is_binary(&1["path"]))

    {files, changed} =
      Enum.reduce(bufs, {%{}, []}, fn b, {files, changed} ->
        path = b["path"]
        f = s.files[path] || %File{path: path, shown: shown(s.cwd, path)}

        case take(s, f, b, now) do
          nil -> {files, changed}
          {f, true} -> {Map.put(files, path, f), [f | changed]}
          {f, false} -> {Map.put(files, path, f), changed}
        end
      end)

    order = for b <- bufs, Map.has_key?(files, b["path"]), uniq: true, do: b["path"]
    {%{s | files: files, order: order}, Enum.reverse(changed), order != s.order}
  end

  # One buffer of kiri's state: the file, and whether it changed.
  defp take(s, f, b, now) do
    moved = f.version != b["version"]

    f =
      if moved do
        case Session.call(s.session, "get_text", %{path: f.path}) do
          {:ok, got} ->
            lines = split(got["text"])

            heat =
              if f.version == nil, do: List.duplicate(0, length(lines)), else: Diff.heat(f.lines, f.heat, lines, now)

            %{f | lines: lines, heat: heat, version: got["version"]}

          _ ->
            nil
        end
      else
        f
      end

    if f do
      was = f.modified
      base_moved = f.base == nil or (not b["modified"] and (moved or f.modified))

      f =
        cond do
          f.base == nil and b["modified"] -> %{f | base: disk(s.cwd, f.path)}
          base_moved -> %{f | base: f.lines}
          true -> f
        end

      f = %{f | modified: b["modified"]}
      changed = moved or was != f.modified or not Map.has_key?(s.files, f.path)
      {if(changed or f.record == nil, do: made(f), else: f), changed}
    end
  end

  # What does not depend on the time, made once per change.
  defp made(f) do
    shape =
      for line <- f.lines do
        line = String.replace(line, "\t", "    ")
        ind = byte_size(line) - byte_size(String.trim_leading(line, " "))
        [min(ind, @shape_max), min(String.length(line), @shape_max)]
      end

    %{
      f
      | record: %{
          path: f.shown,
          lines: length(f.lines),
          shape: shape,
          diff: if(f.base, do: Diff.unified(f.shown, f.base, f.lines), else: ""),
          mermaid: Diff.diagrams(f.path, f.lines)
        }
    }
  end

  @doc false
  def record(f, now) do
    heat = for {t, i} <- Enum.with_index(f.heat), t > now - @fade, do: [i, t]
    Map.merge(f.record, %{modified: f.modified, heat: heat, now: now})
  end

  defp shown(cwd, path) do
    rel = Path.relative_to(Path.expand(path, cwd), cwd)
    if Path.type(rel) == :absolute, do: path, else: rel
  end

  defp disk(cwd, path) do
    case Elixir.File.read(Path.expand(path, cwd)) do
      {:ok, text} ->
        text = String.replace(text, "\r\n", "\n")
        split(if String.ends_with?(text, "\n"), do: binary_part(text, 0, byte_size(text) - 1), else: text)

      _ ->
        []
    end
  end

  defp split(""), do: []
  defp split(text), do: String.split(text, "\n")

  defp publish(s, event), do: Phoenix.PubSub.broadcast(KiriHub.PubSub, topic(s.socket), {:view, s.socket, event})

  defp now, do: System.os_time(:millisecond)
end

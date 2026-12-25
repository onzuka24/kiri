defmodule KiriHub.Desk do
  @moduledoc """
  The desk of a kiri (#192): the panels of the desk's page
  (`KiriHubWeb.DeskLive`), and where each is. A panel is a terminal
  (`KiriHub.Term`: an AI agent, the lookout, a shell), an editor of one
  file (`KiriHubWeb.EditLive` in the panel), or the status: the hub's top
  page (`KiriHubWeb.ViewLive` in the panel), whose agents and lookouts
  bring their panels to the front (`goto/2`, by the cell), and whose files
  open in an editor's panel (`edit/3`). A memo (#199, `memo/1`) is an
  editor's panel too, of a new empty file under `.kiri/memo/`. A drawing
  (#265, `draw/1`) is a panel of its own: the browser draws (lines, boxes,
  ellipses, arrows, text: assets/js/draw.js) and the page writes its
  shapes to `.kiri/sketch/<date>-<time>.json` as they change, and the
  picture beside it (`.png`) when it is saved or copied (`sketch/2`). A web
  panel (#225) shows a web app running on this machine (`url`: http or
  https on localhost or 127.0.0.1, `web_url/1`) in a frame of the page,
  reloaded on each save when `reload` is on; through the hub's relay
  (#226, `KiriHub.Relay`) when `relay` is one (`%{pid, port, key}`): for
  an app that keeps out of frames, or a browser on another machine. A
  relay is not there at first (nil); `:off` when the person turned it off.

  At first the desk is the Ghostty grid's seven cells (#103, `cccc/kksl`):
  four agents above; below, an editor of kiri's file, the status and the
  lookout. A terminal is a login shell
  (`$SHELL -l`, for the person's PATH) with the cell's line typed into it,
  as the grid types it (`KIRI_CELL=1 KIRI_AGENT=claude claude`, but not
  the grid's `CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1` of #224), and
  KIRI_SOCKET this kiri's. The shell of an agent's or the lookout's cell
  has its `KIRI_CELL` too, as the grid's splits do: an agent started there
  by hand, after the one typed has quit (its conversation gone), is still
  the cell's, and its conversation goes in the record. The agents' commands are those of
  `KIRI_HUB_AGENTS` (split by `,`, in turn, the last again), else `claude`;
  one added on the page is the service picked there (`services/0`, #200)
  with the arguments written.

  The first agents and the lookout go on with the conversations of the
  desk before (as the grid's 'gridresume'): Claude Code's with `--resume`.
  Which cell of the desk had which conversation is what the agents' hooks
  told kiri (kiri's `agents`, the rows whose `place` is `desk`: the
  desk's terminals have `KIRI_PLACE=desk`), kept in `.kiri/desk.json` of
  kiri's working directory. A cell whose agent ended (`/exit`, its panel
  closed) goes from it; the desk's end (kiri's, the hub's) keeps it. The
  lookout's cell records only a lookout's conversation (the row's `role`:
  a Claude Code started there by hand is none), and a conversation goes on
  only while Claude Code's file of it (`transcript`) is there: one never
  given a prompt has none, and `claude --resume` of it would fail again
  at each desk.

  Where a panel is, is a share of the desk's width and height (`x` `y` `w`
  `h`, from 0 to 1), so that it fits a window of any size; `min` and `max`
  hide it in the dock and fill the desk with it; `z` is its order. The
  panels and the terminals stay while the hub follows the kiri (one page,
  many pages or none): they go with that kiri's session. Every change goes
  to the pages on `topic/1` as `{:desk, panels}`, and a panel brought to
  the front by `goto` or `edit` as `{:desk_focus, id}` too.
  """

  use GenServer, restart: :temporary

  alias KiriHub.Kiri.Session
  alias KiriHub.{Relay, Term}

  @kinds ~w(agent lookout status shell editor web)

  # The AI services an agent's panel is started with (#200): the agents
  # kiri knows (`kiri_mcp.AGENTS`), the command of each.
  @services [
    %{cmd: "claude", label: "Claude Code"},
    %{cmd: "agy", label: "Antigravity"},
    %{cmd: "codex", label: "Codex CLI"}
  ]
  @memo_dir ".kiri/memo"
  @sketch_dir ".kiri/sketch"
  @record ".kiri/desk.json"

  def start_link(opts) do
    socket = Keyword.fetch!(opts, :socket)
    GenServer.start_link(__MODULE__, socket, name: via(socket))
  end

  def via(socket), do: {:via, Registry, {KiriHub.Kiri.Registry, {:desk, socket}}}
  def topic(socket), do: "desk:" <> socket

  @doc "The panels of the kiri at `socket` (the desk starts with the grid's), or nil when that kiri is gone."
  def join(socket) do
    with {:ok, pid} <- ensure(socket), do: GenServer.call(pid, :panels, 15_000), else: (_ -> nil)
  catch
    :exit, _ -> nil
  end

  @doc """
  Adds a panel: `agent` (`cmd`, else the next of the agents' commands),
  `shell`, `editor` (`path`, else the files to pick from), `lookout`,
  `status` or `web` (`url`, as `web_url/1` takes it). Answers `{:ok, id}`.
  """
  def add(socket, kind, opts \\ []) when kind in @kinds, do: call(socket, {:add, kind, opts})

  @doc """
  The AI services to pick from when an agent's panel is added (#200):
  `%{cmd, label}`, the built-in ones, then the commands of
  `KIRI_HUB_AGENTS` that are none of them (by their first word).
  """
  def services do
    known = MapSet.new(@services, & &1.cmd)
    more = for c <- Enum.uniq(agent_cmds()), not MapSet.member?(known, first(c)), do: %{cmd: c, label: c}
    @services ++ more
  end

  def close(socket, id), do: call(socket, {:close, id})
  def front(socket, id), do: call(socket, {:front, id})

  @doc "Moves or sizes a panel: `x` `y` `w` `h` as shares of the desk."
  def place(socket, id, geom), do: call(socket, {:place, id, geom})

  @doc "Hides a panel in the dock, or shows it again (`min`); fills the desk with it, or not (`max`)."
  def set(socket, id, flags), do: call(socket, {:set, id, flags})

  @doc "The file of an editor's panel."
  def open(socket, id, path), do: call(socket, {:open, id, path})

  @doc "The address of a web panel (as `web_url/1` takes it)."
  def go(socket, id, url), do: call(socket, {:go, id, url})

  @doc "Whether a web panel reloads on each save."
  def reload(socket, id, on) when is_boolean(on), do: call(socket, {:reload, id, on})

  @doc "Whether a web panel shows its app through the hub's relay (#226)."
  def relay(socket, id, on) when is_boolean(on), do: call(socket, {:relay, id, on})

  @doc """
  The address a web panel may show (#225): http or https on localhost or
  127.0.0.1, at any port (the page's CSP frames these only, and the relay
  of #226 passes to these only). A bare `localhost:3000` is taken as http.
  `{:ok, url}` or `{:error, why}`.
  """
  def web_url(url) when is_binary(url) do
    url = String.trim(url)
    url = if url =~ ~r{^[a-z][a-z0-9+.-]*://}i, do: url, else: "http://" <> url

    case if(url =~ ~r/[\x00-\x20\x7f]/, do: :spaces, else: URI.new(url)) do
      :spaces ->
        {:error, "an address has no spaces"}

      # The hub's own pages are not framed (and would be its origin).
      {:ok, %URI{scheme: scheme, host: host, port: port, userinfo: nil}}
      when scheme in ["http", "https"] and host in ["localhost", "127.0.0.1"] ->
        if port == KiriHub.port(), do: {:error, "that is the hub itself"}, else: {:ok, url}

      _ ->
        {:error, "a web panel shows http://localhost:… or http://127.0.0.1:… (an app on this machine)"}
    end
  end

  def web_url(_), do: {:error, "no address"}

  @doc """
  Whether the app at `url` answers, and lets a page of another origin (the
  hub's) show it in a frame (#225): `:ok`; `{:refused, why}` when its
  `X-Frame-Options` or its CSP's `frame-ancestors` keep it out (the
  browser then shows an error in the frame: the app opens in a tab of its
  own, or through #226); `{:down, why}` when nothing answers there yet.
  The hub asks once (a GET, redirects followed) when a web panel shows an
  address; what the browser does decides in the end.
  """
  def framing(url) do
    {:ok, _} = Application.ensure_all_started(:inets)
    if String.starts_with?(url, "https:"), do: Application.ensure_all_started(:ssl)
    # (Only on this machine: a development server's certificate is its own.)
    opts = [timeout: 3_000, connect_timeout: 2_000, autoredirect: true, ssl: [verify: :verify_none]]

    case :httpc.request(:get, {String.to_charlist(url), [{~c"accept", ~c"text/html"}]}, opts, body_format: :binary) do
      {:ok, {_status, headers, _body}} -> frame_headers(headers)
      {:error, {:failed_connect, _}} -> {:down, "nothing answers there (yet?)"}
      {:error, :timeout} -> {:down, "it did not answer in 3 seconds"}
      {:error, e} -> {:down, inspect(e)}
    end
  end

  # `frame-ancestors` comes before `X-Frame-Options` (browsers do so). The
  # sources are read loosely: any that names this machine may let it in.
  defp frame_headers(headers) do
    h = for {k, v} <- headers, do: {String.downcase(to_string(k)), String.trim(to_string(v))}

    ancestors =
      for {"content-security-policy", v} <- h,
          d <- String.split(v, ";"),
          [name | srcs] <- [String.split(d)],
          String.downcase(name) == "frame-ancestors",
          do: srcs

    xfo = for {"x-frame-options", v} <- h, do: String.upcase(v)

    cond do
      ancestors != [] ->
        srcs = List.flatten(ancestors)
        here = Enum.any?(srcs, &(&1 == "*" or &1 =~ ~r/localhost|127\.0\.0\.1|^https?:\*?$/))
        if here, do: :ok, else: {:refused, "its Content-Security-Policy says frame-ancestors #{Enum.join(srcs, " ")}"}

      Enum.any?(xfo, &(&1 in ["DENY", "SAMEORIGIN"])) ->
        {:refused, "it says X-Frame-Options: #{hd(xfo)}"}

      true ->
        :ok
    end
  end

  @doc "Brings the panel of `cell` (an agent's `1`, the lookout's `L`) to the front, out of the dock: `{:ok, id}`."
  def goto(socket, cell), do: call(socket, {:goto, cell})

  @doc """
  `path` in an editor's panel, at `line` (from 1, or nil): the panel of
  that file brought to the front, else a new one. `{:ok, id}`.
  """
  def edit(socket, path, line \\ nil), do: call(socket, {:edit, path, line})

  @doc """
  A memo (#199): a new empty file `.kiri/memo/<date>-<time>.md` under
  kiri's directory (the folder made the first time), in an editor's panel
  in front. `{:ok, id}`.
  """
  def memo(socket), do: call(socket, :memo)

  @doc """
  A drawing (#265): a new file of shapes `.kiri/sketch/<date>-<time>.json`
  under kiri's directory (none yet), in a drawing's panel in front.
  `{:ok, id}`.
  """
  def draw(socket), do: call(socket, :draw)

  @doc """
  The files of the drawing's panel `id`: `{:ok, shapes, picture, {shapes,
  picture}}`, the absolute paths of its shapes (`.json`) and of its
  picture (`.png`), then the same relative to kiri's directory. Else
  `{:error, why}`.
  """
  def sketch(socket, id), do: call(socket, {:sketch, id})

  @doc "Whether `path`, relative to kiri's directory, is a memo's (saved as it is typed)."
  def memo?(path) when is_binary(path), do: String.starts_with?(path, @memo_dir <> "/")
  def memo?(_), do: false

  defp call(socket, msg) do
    GenServer.call(via(socket), msg, 15_000)
  catch
    :exit, _ -> {:error, "this kiri is gone"}
  end

  defp ensure(socket) do
    case DynamicSupervisor.start_child(KiriHub.Kiri.Sessions, {__MODULE__, socket: socket}) do
      {:ok, pid} -> {:ok, pid}
      {:error, {:already_started, pid}} -> {:ok, pid}
      error -> error
    end
  end

  defp conf, do: Application.get_env(:kiri_hub, :desk, [])

  @impl true
  def init(socket) do
    case Registry.lookup(KiriHub.Kiri.Registry, socket) do
      [{session, _}] ->
        Process.monitor(session)
        Phoenix.PubSub.subscribe(KiriHub.PubSub, Session.topic(socket))
        snap = Session.snapshot(session)
        cwd = snap.state["cwd"] || File.cwd!()
        file = snap.state["path"] && Path.relative_to(Path.expand(snap.state["path"], cwd), cwd)
        # The conversations to go on with, and what is recorded from now.
        record = read_record(cwd)
        s = %{socket: socket, cwd: cwd, panels: [], next: 1, z: 0}
        s = Map.merge(s, %{resume: record, sessions: record, seen: desk_cells(snap.agents)})
        # The terminals start under the same supervisor as the desk: once
        # the desk has started (the supervisor waits for init).
        {:ok, s, {:continue, {:first, file}}}

      [] ->
        {:stop, :normal}
    end
  end

  # The first panels (#195): for a kiri the hub started (a person working in
  # the browser), the Ghostty grid's seven and kiri itself in the dock; for
  # a kiri started elsewhere (a terminal, Ghostty: its agents are there), an
  # editor and the status, the agents added by hand. `layout` (the tests):
  # `:none`, `:grid`, `:light`.
  defp first(s, file) do
    case conf()[:layout] || if(KiriHub.Projects.owned?(s.socket), do: :own, else: :light) do
      :none -> s
      :grid -> grid(s, file)
      :own -> s |> grid(file) |> own_kiri()
      :light -> light(s, file)
    end
  end

  defp light(s, file) do
    Enum.reduce([{"editor", [path: file], {0.0, 0.0, 0.6, 1.0}}, {"status", [], {0.6, 0.0, 0.4, 1.0}}], s, &place/2)
  end

  # kiri's own screen (its terminal, `KiriHub.Projects`'), in the dock.
  defp own_kiri(s) do
    k = %{id: "kiri", kind: "kiri", cell: "K", title: "K kiri", path: nil, line: nil, url: nil}
    k = Map.merge(k, %{reload: false, relay: nil})
    k = Map.merge(k, %{min: true, max: false})
    k = Map.merge(k, %{x: 0.1, y: 0.08, w: 0.6, h: 0.7, z: s.z + 1})
    %{s | panels: s.panels ++ [k], z: s.z + 1}
  end

  defp place({kind, opts, {x, y, w, h}}, s) do
    {:ok, _, s} = make(s, kind, Keyword.put(opts, :at, %{x: x + 0.004, y: y + 0.006, w: w - 0.008, h: h - 0.012}))
    s
  end

  # The Ghostty grid's cells (cccc/kksl), with a little room between them.
  defp grid(s, file) do
    places = [
      {"agent", [resume: true], {0.0, 0.0, 0.25, 0.5}},
      {"agent", [resume: true], {0.25, 0.0, 0.25, 0.5}},
      {"agent", [resume: true], {0.5, 0.0, 0.25, 0.5}},
      {"agent", [resume: true], {0.75, 0.0, 0.25, 0.5}},
      {"editor", [path: file], {0.0, 0.5, 0.5, 0.5}},
      {"status", [], {0.5, 0.5, 0.25, 0.5}},
      {"lookout", [resume: true], {0.75, 0.5, 0.25, 0.5}}
    ]

    Enum.reduce(places, s, &place/2)
  end

  @impl true
  def handle_continue({:first, file}, s), do: {:noreply, tell(first(s, file))}

  @impl true
  def handle_call(:panels, _, s), do: {:reply, s.panels, s}

  def handle_call({:add, kind, opts}, _, s) do
    case make(s, kind, opts) do
      {:ok, id, s} -> {:reply, {:ok, id}, tell(s)}
      {:error, _} = e -> {:reply, e, s}
    end
  end

  def handle_call({:close, id}, _, s) do
    case find(s, id) do
      nil ->
        {:reply, {:error, "no such panel"}, s}

      %{kind: "kiri"} ->
        {:reply, {:error, "kiri itself: quit it with :q in its panel, or close the project"}, s}

      p ->
        if term?(p), do: Term.stop(s.socket, id)
        unrelay(p)
        {:reply, :ok, tell(%{s | panels: Enum.reject(s.panels, &(&1.id == id))})}
    end
  end

  def handle_call({:front, id}, _, s), do: update(s, id, &%{&1 | z: s.z + 1}, z: s.z + 1)

  def handle_call({:place, id, g}, _, s) do
    with {:ok, x} <- share(g["x"]), {:ok, y} <- share(g["y"]), {:ok, w} <- share(g["w"]), {:ok, h} <- share(g["h"]) do
      update(s, id, &%{&1 | x: x, y: y, w: max(w, 0.05), h: max(h, 0.05), max: false})
    else
      _ -> {:reply, {:error, "a place is four shares of the desk"}, s}
    end
  end

  def handle_call({:set, id, flags}, _, s) do
    set = fn p ->
      p = if is_boolean(flags["min"]), do: %{p | min: flags["min"]}, else: p
      p = if is_boolean(flags["max"]), do: %{p | max: flags["max"], min: false}, else: p
      %{p | z: s.z + 1}
    end

    update(s, id, set, z: s.z + 1)
  end

  def handle_call({:open, id, path}, _, s) when is_binary(path) do
    update(s, id, fn p -> if p.kind == "editor", do: %{p | path: path, line: nil, title: "edit " <> path}, else: p end)
  end

  def handle_call({:go, id, url}, _, s) do
    case {find(s, id), web_url(url)} do
      {%{kind: "web"} = p, {:ok, url}} ->
        with %{pid: pid} <- p.relay, do: Relay.retarget(pid, url)
        update(s, id, &%{&1 | url: url, title: web_title(url)})

      {%{kind: "web"}, {:error, _} = e} ->
        {:reply, e, s}

      {nil, _} ->
        {:reply, {:error, "no such panel"}, s}

      _ ->
        {:reply, {:error, "not a web panel"}, s}
    end
  end

  def handle_call({:reload, id, on}, _, s) do
    case find(s, id) do
      %{kind: "web"} -> update(s, id, &%{&1 | reload: on})
      nil -> {:reply, {:error, "no such panel"}, s}
      _ -> {:reply, {:error, "not a web panel"}, s}
    end
  end

  def handle_call({:relay, id, on}, _, s) do
    case {find(s, id), on} do
      {nil, _} ->
        {:reply, {:error, "no such panel"}, s}

      {%{kind: "web", relay: %{pid: pid}}, true} ->
        if Process.alive?(pid), do: {:reply, :ok, s}, else: start_relay(s, id)

      {%{kind: "web"}, true} ->
        start_relay(s, id)

      {%{kind: "web"} = p, false} ->
        unrelay(p)
        update(s, id, &%{&1 | relay: :off})

      _ ->
        {:reply, {:error, "not a web panel"}, s}
    end
  end

  def handle_call({:goto, cell}, _, s) do
    case Enum.find(s.panels, &(&1.cell != nil and &1.cell == cell)) do
      nil -> {:reply, {:error, "no panel of cell #{cell}"}, s}
      p -> focus(s, p.id, & &1)
    end
  end

  def handle_call({:edit, path, line}, _, s) when is_binary(path) do
    line = if is_integer(line) and line >= 1, do: line

    case Enum.find(s.panels, &(&1.kind == "editor" and &1.path == path)) do
      nil ->
        case make(s, "editor", path: path, line: line) do
          {:ok, id, s} -> focus(s, id, & &1)
          {:error, _} = e -> {:reply, e, s}
        end

      p ->
        focus(s, p.id, &if(line, do: %{&1 | line: line}, else: &1))
    end
  end

  def handle_call(:memo, _, s) do
    stamp = NaiveDateTime.local_now() |> Calendar.strftime("%Y%m%d-%H%M%S")

    case new_memo(s.cwd, stamp, 1) do
      {:ok, path} ->
        case make(s, "editor", path: path, title: "memo " <> Path.basename(path, ".md")) do
          {:ok, id, s} -> focus(s, id, & &1)
          {:error, _} = e -> {:reply, e, s}
        end

      {:error, e} ->
        {:reply, {:error, "#{@memo_dir}: #{inspect(e)}"}, s}
    end
  end

  def handle_call(:draw, _, s) do
    stamp = NaiveDateTime.local_now() |> Calendar.strftime("%Y%m%d-%H%M%S")

    case new_file(s.cwd, @sketch_dir, stamp, ".json", ~s({"shapes": []}\n), 1) do
      {:ok, path} ->
        case make(s, "draw", path: path, title: "draw " <> Path.basename(path, ".json")) do
          {:ok, id, s} -> focus(s, id, & &1)
          {:error, _} = e -> {:reply, e, s}
        end

      {:error, e} ->
        {:reply, {:error, "#{@sketch_dir}: #{inspect(e)}"}, s}
    end
  end

  def handle_call({:sketch, id}, _, s) do
    case find(s, id) do
      %{kind: "draw", path: path} ->
        picture = Path.rootname(path) <> ".png"
        {:reply, {:ok, Path.join(s.cwd, path), Path.join(s.cwd, picture), {path, picture}}, s}

      _ ->
        {:reply, {:error, "no drawing's panel #{id}"}, s}
    end
  end

  defp new_memo(cwd, stamp, n), do: new_file(cwd, @memo_dir, stamp, ".md", "", n)

  # A file of its own: made only when there is none of that name (two memos
  # or drawings in one second, or two desks), never written over.
  defp new_file(cwd, dir, stamp, ext, text, n) do
    path = Path.join(dir, if(n == 1, do: stamp, else: "#{stamp}-#{n}") <> ext)

    with :ok <- File.mkdir_p(Path.join(cwd, dir)) do
      case File.write(Path.join(cwd, path), text, [:exclusive]) do
        :ok -> {:ok, path}
        {:error, :eexist} when n < 100 -> new_file(cwd, dir, stamp, ext, text, n + 1)
        error -> error
      end
    end
  end

  # Out of the dock and in front, and the pages told to show it.
  defp focus(s, id, fun) do
    s = %{s | z: s.z + 1}
    panels = Enum.map(s.panels, fn p -> if p.id == id, do: %{fun.(p) | min: false, z: s.z}, else: p end)
    s = tell(%{s | panels: panels})
    Phoenix.PubSub.broadcast(KiriHub.PubSub, topic(s.socket), {:desk_focus, id})
    {:reply, {:ok, id}, s}
  end

  @impl true
  def handle_info({:DOWN, _, :process, _, _}, s), do: {:stop, :normal, s}
  def handle_info({:kiri, _, {:agents, rows}}, s), do: {:noreply, follow(s, rows)}
  def handle_info(_, s), do: {:noreply, s}

  # kiri's agents now: the desk's cells' conversations recorded, a cell
  # whose agent was there and is not now taken out (`/clear` ends one and
  # starts another: out, then in again).
  defp follow(s, rows) do
    now = desk_rows(rows)

    sessions =
      for {cell, r} <- now,
          is_binary(r["agent"]) and is_binary(r["session_id"]),
          cell != "L" or r["role"] == "lookout",
          reduce: s.sessions do
        acc -> Map.put(acc, cell, conversation(r))
      end

    seen = MapSet.new(Map.keys(now))
    sessions = Map.drop(sessions, MapSet.to_list(MapSet.difference(s.seen, seen)))
    if sessions != s.sessions, do: write_record(s.cwd, sessions)
    %{s | sessions: sessions, seen: seen}
  end

  defp desk_rows(rows) do
    for r <- rows, r["place"] == "desk", is_binary(r["cell"]), into: %{}, do: {r["cell"], r}
  end

  defp desk_cells(rows), do: MapSet.new(Map.keys(desk_rows(rows)))

  # A cell's conversation as recorded: the agent, the session and, when
  # the hook told it, Claude Code's file of it.
  defp conversation(r) do
    c = %{"agent" => r["agent"], "session_id" => r["session_id"]}
    if is_binary(r["transcript"]), do: Map.put(c, "transcript", r["transcript"]), else: c
  end

  @doc "The desk's record of its cells' conversations under `cwd`: `%{cell => %{\"agent\", \"session_id\"}}` (and `\"transcript\"` when known)."
  def read_record(cwd) do
    with {:ok, text} <- File.read(Path.join(cwd, @record)),
         {:ok, %{"cells" => cells}} when is_map(cells) <- Jason.decode(text) do
      for {cell, %{"agent" => a, "session_id" => id} = c} <- cells,
          is_binary(a) and is_binary(id) and id != "",
          into: %{} do
        {cell, conversation(c)}
      end
    else
      _ -> %{}
    end
  end

  # Written at each change; with no conversation, removed.
  defp write_record(cwd, sessions) when map_size(sessions) == 0, do: File.rm(Path.join(cwd, @record))

  defp write_record(cwd, sessions) do
    path = Path.join(cwd, @record)
    File.mkdir_p(Path.dirname(path))
    File.write(path, Jason.encode!(%{"cells" => sessions}, pretty: true) <> "\n")
  end

  @doc """
  `cmd` going on with the conversation `r` (`read_record/1`'s) when it can:
  Claude Code's `--resume`, for a command that starts Claude Code where
  Claude Code was and whose file of the conversation is there (or not
  known). Else `cmd` as it is.
  """
  def resumed(cmd, %{"agent" => "claude", "session_id" => id} = r) do
    program = cmd |> String.split() |> Enum.find("", &(not String.contains?(&1, "="))) |> Path.basename()
    kept = not is_binary(r["transcript"]) or File.exists?(r["transcript"])
    if program == "claude" and kept, do: cmd <> " --resume '" <> String.replace(id, "'", "'\\''") <> "'", else: cmd
  end

  def resumed(cmd, _), do: cmd

  @impl true
  def terminate(_, s) do
    for p <- s.panels, term?(p), do: Term.stop(s.socket, p.id)
    Enum.each(s.panels, &unrelay/1)
    :ok
  end

  defp start_relay(s, id) do
    case Relay.start(url: find(s, id).url, owner: self()) do
      {:ok, pid} ->
        %{port: port, key: key} = Relay.info(pid)
        update(s, id, &%{&1 | relay: %{pid: pid, port: port, key: key}})

      {:error, e} ->
        {:reply, {:error, "the relay did not start: #{inspect(e)}"}, s}
    end
  end

  defp unrelay(%{relay: %{pid: pid}}), do: Relay.stop(pid)
  defp unrelay(_), do: :ok

  # The panels whose terminals are the desk's (kiri's own is the project's).
  defp term?(p), do: p.kind not in ["editor", "status", "kiri", "web", "draw"]

  defp update(s, id, fun, more \\ []) do
    case find(s, id) do
      nil ->
        {:reply, {:error, "no such panel"}, s}

      _ ->
        s = Map.merge(s, Map.new(more))
        panels = Enum.map(s.panels, fn p -> if p.id == id, do: fun.(p), else: p end)
        {:reply, :ok, tell(%{s | panels: panels})}
    end
  end

  defp find(s, id), do: Enum.find(s.panels, &(&1.id == id))

  defp tell(s) do
    Phoenix.PubSub.broadcast(KiriHub.PubSub, topic(s.socket), {:desk, s.panels})
    s
  end

  defp share(v) when is_number(v) and v >= -1 and v <= 2, do: {:ok, v / 1}
  defp share(_), do: :error

  # A new panel (its terminal started), on top, where it was asked to be or
  # a little below and right of the one added before.
  defp make(s, kind, opts) do
    id = "p#{s.next}"
    n = length(Enum.filter(s.panels, &(&1.kind == kind)))
    at = opts[:at] || %{x: 0.12 + 0.03 * rem(s.next, 8), y: 0.08 + 0.03 * rem(s.next, 8), w: 0.42, h: 0.46}
    blank = %{min: false, max: false, path: nil, line: nil, url: nil, reload: false, relay: nil, cell: nil, title: kind}
    panel = Map.merge(at, Map.merge(blank, %{id: id, kind: kind, z: s.z + 1}))

    result =
      case kind do
        "editor" ->
          title = opts[:title] || if(opts[:path], do: "edit " <> opts[:path], else: "edit")
          {:ok, %{panel | path: opts[:path], line: opts[:line], title: title}}

        "status" ->
          {:ok, %{panel | cell: "S", title: "S status"}}

        "draw" ->
          {:ok, %{panel | path: opts[:path], title: opts[:title] || "draw"}}

        "web" ->
          with {:ok, url} <- web_url(opts[:url]), do: {:ok, %{panel | url: url, title: web_title(url)}}

        _ ->
          {cell, title, line} = line(s, kind, n, opts)

          env = Term.env(s.socket) |> List.keystore("KIRI_CELL", 0, {"KIRI_CELL", cell || false})
          term = [socket: s.socket, id: id, argv: [shell(), "-l"], cwd: s.cwd, env: env, type: line]

          case Term.start(term) do
            {:ok, _} -> {:ok, %{panel | cell: cell, title: title}}
            {:error, e} -> {:error, "the terminal did not start: #{inspect(e)}"}
          end
      end

    case result do
      {:ok, panel} -> {:ok, id, %{s | panels: s.panels ++ [panel], next: s.next + 1, z: s.z + 1}}
      error -> error
    end
  end

  # A web panel's title: the address without the scheme.
  defp web_title(url), do: "web " <> String.replace(url, ~r{^https?://}, "")

  # What is typed into the cell's shell, as the grid's `starts` types it.
  defp line(s, "agent", _, opts) do
    cell = s.panels |> Enum.map(&(&1.cell && Integer.parse(&1.cell))) |> Enum.reduce(0, &max(n(&1), &2)) |> Kernel.+(1)
    cmd = opts[:cmd] || agent_cmd(cell)
    kind = first(cmd)
    agent = if kind =~ ~r/^[A-Za-z0-9._-]+$/, do: " KIRI_AGENT=#{kind}", else: ""
    cmd = again(s, to_string(cell), cmd, opts)
    {to_string(cell), "#{cell} #{kind}", "KIRI_CELL=#{cell}#{agent} #{cmd}\r"}
  end

  defp line(s, "lookout", _, opts),
    do: {"L", "L lookout", "KIRI_CELL=L KIRI_ROLE=lookout #{again(s, "L", "claude --agent kiri:kiri-lookout", opts)}\r"}

  defp line(_, "shell", n, _), do: {nil, "shell #{n + 1}", nil}

  # The first panels go on with the desk's conversations of before.
  defp again(s, cell, cmd, opts), do: if(opts[:resume], do: resumed(cmd, s.resume[cell]), else: cmd)

  defp n({n, ""}), do: n
  defp n(_), do: 0

  defp agent_cmd(cell) do
    cmds = agent_cmds()
    Enum.at(cmds, cell - 1) || List.last(cmds) || "claude"
  end

  defp agent_cmds do
    (conf()[:agents] || System.get_env("KIRI_HUB_AGENTS") || "claude")
    |> String.split(",", trim: true)
    |> Enum.map(&String.trim/1)
    |> Enum.reject(&(&1 == ""))
  end

  # The command's program, by its name: an agent's kind.
  defp first(cmd), do: cmd |> String.split() |> List.first("") |> Path.basename()

  defp shell, do: conf()[:shell] || System.get_env("SHELL") || "/bin/sh"
end

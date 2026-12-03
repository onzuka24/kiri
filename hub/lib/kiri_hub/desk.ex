defmodule KiriHub.Desk do
  @moduledoc """
  The desk of a kiri (#192): the panels of the desk's page
  (`KiriHubWeb.DeskLive`), and where each is. A panel is a terminal
  (`KiriHub.Term`: an AI agent, the lookout, a shell), an editor of one
  file (`KiriHubWeb.EditLive` in the panel), or the status: the hub's top
  page (`KiriHubWeb.ViewLive` in the panel), whose agents and lookouts
  bring their panels to the front (`goto/2`, by the cell), and whose files
  open in an editor's panel (`edit/3`). A memo (#199, `memo/1`) is an
  editor's panel too, of a new empty file under `.kiri/memo/`.

  At first the desk is the Ghostty grid's seven cells (#103, `cccc/kksl`):
  four agents above; below, an editor of kiri's file, the status and the
  lookout. A terminal is a login shell
  (`$SHELL -l`, for the person's PATH) with the cell's line typed into it,
  as the grid types it: `KIRI_CELL=1 KIRI_AGENT=claude claude`, and
  KIRI_SOCKET this kiri's. The agents' commands are those of
  `KIRI_HUB_AGENTS` (split by `,`, in turn, the last again), else `claude`;
  one added on the page is the service picked there (`services/0`, #200)
  with the arguments written.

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
  alias KiriHub.Term

  @kinds ~w(agent lookout status shell editor)

  # The AI services an agent's panel is started with (#200): the agents
  # kiri knows (`kiri_mcp.AGENTS`), the command of each.
  @services [
    %{cmd: "claude", label: "Claude Code"},
    %{cmd: "agy", label: "Antigravity"},
    %{cmd: "codex", label: "Codex CLI"}
  ]
  @memo_dir ".kiri/memo"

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
  `shell`, `editor` (`path`, else the files to pick from), `lookout` or
  `status`. Answers `{:ok, id}`.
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
        snap = Session.snapshot(session)
        cwd = snap.state["cwd"] || File.cwd!()
        file = snap.state["path"] && Path.relative_to(Path.expand(snap.state["path"], cwd), cwd)
        s = %{socket: socket, cwd: cwd, panels: [], next: 1, z: 0}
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
    k = %{id: "kiri", kind: "kiri", cell: "K", title: "K kiri", path: nil, line: nil, min: true, max: false}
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
      {"agent", [], {0.0, 0.0, 0.25, 0.5}},
      {"agent", [], {0.25, 0.0, 0.25, 0.5}},
      {"agent", [], {0.5, 0.0, 0.25, 0.5}},
      {"agent", [], {0.75, 0.0, 0.25, 0.5}},
      {"editor", [path: file], {0.0, 0.5, 0.5, 0.5}},
      {"status", [], {0.5, 0.5, 0.25, 0.5}},
      {"lookout", [], {0.75, 0.5, 0.25, 0.5}}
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

  # An empty file of its own: made only when there is none of that name
  # (two memos in one second, or two desks), never written over.
  defp new_memo(cwd, stamp, n) do
    path = Path.join(@memo_dir, if(n == 1, do: stamp, else: "#{stamp}-#{n}") <> ".md")

    with :ok <- File.mkdir_p(Path.join(cwd, @memo_dir)) do
      case File.write(Path.join(cwd, path), "", [:exclusive]) do
        :ok -> {:ok, path}
        {:error, :eexist} when n < 100 -> new_memo(cwd, stamp, n + 1)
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
  def handle_info(_, s), do: {:noreply, s}

  @impl true
  def terminate(_, s) do
    for p <- s.panels, term?(p), do: Term.stop(s.socket, p.id)
    :ok
  end

  # The panels whose terminals are the desk's (kiri's own is the project's).
  defp term?(p), do: p.kind not in ["editor", "status", "kiri"]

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
    blank = %{min: false, max: false, path: nil, line: nil, cell: nil, title: kind}
    panel = Map.merge(at, Map.merge(blank, %{id: id, kind: kind, z: s.z + 1}))

    result =
      case kind do
        "editor" ->
          title = opts[:title] || if(opts[:path], do: "edit " <> opts[:path], else: "edit")
          {:ok, %{panel | path: opts[:path], line: opts[:line], title: title}}

        "status" ->
          {:ok, %{panel | cell: "S", title: "S status"}}

        _ ->
          {cell, title, line} = line(s, kind, n, opts)

          term = [socket: s.socket, id: id, argv: [shell(), "-l"], cwd: s.cwd, env: Term.env(s.socket), type: line]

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

  # What is typed into the cell's shell, as the grid's `starts` types it.
  defp line(s, "agent", _, opts) do
    cell = s.panels |> Enum.map(&(&1.cell && Integer.parse(&1.cell))) |> Enum.reduce(0, &max(n(&1), &2)) |> Kernel.+(1)
    cmd = opts[:cmd] || agent_cmd(cell)
    kind = first(cmd)
    agent = if kind =~ ~r/^[A-Za-z0-9._-]+$/, do: " KIRI_AGENT=#{kind}", else: ""
    {to_string(cell), "#{cell} #{kind}", "KIRI_CELL=#{cell}#{agent} #{cmd}\r"}
  end

  defp line(_, "lookout", _, _),
    do: {"L", "L lookout", "KIRI_CELL=L KIRI_ROLE=lookout claude --agent kiri:kiri-lookout\r"}

  defp line(_, "shell", n, _), do: {nil, "shell #{n + 1}", nil}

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

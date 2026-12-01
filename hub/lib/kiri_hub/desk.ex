defmodule KiriHub.Desk do
  @moduledoc """
  The desk of a kiri (#192): the panels of the desk's page
  (`KiriHubWeb.DeskLive`), and where each is. A panel is a terminal
  (`KiriHub.Term`: an AI agent, the lookout, the status, a shell) or an
  editor of one file (`KiriHubWeb.EditLive` in the panel).

  At first the desk is the Ghostty grid's seven cells (#103, `cccc/kksl`):
  four agents above; below, an editor of kiri's file, the status
  (`kiri --status`) and the lookout. A terminal is a login shell
  (`$SHELL -l`, for the person's PATH) with the cell's line typed into it,
  as the grid types it: `KIRI_CELL=1 KIRI_AGENT=claude claude`, and
  KIRI_SOCKET this kiri's. The agents' commands are those of
  `KIRI_HUB_AGENTS` (split by `,`, in turn, the last again), else `claude`.

  Where a panel is, is a share of the desk's width and height (`x` `y` `w`
  `h`, from 0 to 1), so that it fits a window of any size; `min` and `max`
  hide it in the dock and fill the desk with it; `z` is its order. The
  panels and the terminals stay while the hub follows the kiri (one page,
  many pages or none): they go with that kiri's session. Every change goes
  to the pages on `topic/1` as `{:desk, panels}`.
  """

  use GenServer, restart: :temporary

  alias KiriHub.Kiri.Session
  alias KiriHub.Term

  @kinds ~w(agent lookout status shell editor)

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

  def close(socket, id), do: call(socket, {:close, id})
  def front(socket, id), do: call(socket, {:front, id})

  @doc "Moves or sizes a panel: `x` `y` `w` `h` as shares of the desk."
  def place(socket, id, geom), do: call(socket, {:place, id, geom})

  @doc "Hides a panel in the dock, or shows it again (`min`); fills the desk with it, or not (`max`)."
  def set(socket, id, flags), do: call(socket, {:set, id, flags})

  @doc "The file of an editor's panel."
  def open(socket, id, path), do: call(socket, {:open, id, path})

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
        if conf()[:layout] == :none, do: {:ok, s}, else: {:ok, s, {:continue, {:grid, file}}}

      [] ->
        {:stop, :normal}
    end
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

    Enum.reduce(places, s, fn {kind, opts, {x, y, w, h}}, s ->
      {:ok, _, s} = make(s, kind, Keyword.put(opts, :at, %{x: x + 0.004, y: y + 0.006, w: w - 0.008, h: h - 0.012}))
      s
    end)
  end

  @impl true
  def handle_continue({:grid, file}, s), do: {:noreply, grid(s, file)}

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

      p ->
        if p.kind != "editor", do: Term.stop(s.socket, id)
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
    update(s, id, fn p -> if p.kind == "editor", do: %{p | path: path, title: "edit " <> path}, else: p end)
  end

  @impl true
  def handle_info({:DOWN, _, :process, _, _}, s), do: {:stop, :normal, s}
  def handle_info(_, s), do: {:noreply, s}

  @impl true
  def terminate(_, s) do
    for p <- s.panels, p.kind != "editor", do: Term.stop(s.socket, p.id)
    :ok
  end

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
    panel = Map.merge(at, %{id: id, kind: kind, z: s.z + 1, min: false, max: false, path: nil, cell: nil, title: kind})

    result =
      case kind do
        "editor" ->
          {:ok, %{panel | path: opts[:path], title: if(opts[:path], do: "edit " <> opts[:path], else: "edit")}}

        _ ->
          {cell, title, line} = line(s, kind, n, opts)

          case Term.start(socket: s.socket, id: id, argv: [shell(), "-l"], cwd: s.cwd, env: env(s), type: line) do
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
    kind = cmd |> String.split() |> List.first("") |> Path.basename()
    agent = if kind =~ ~r/^[A-Za-z0-9._-]+$/, do: " KIRI_AGENT=#{kind}", else: ""
    {to_string(cell), "#{cell} #{kind}", "KIRI_CELL=#{cell}#{agent} #{cmd}\r"}
  end

  defp line(_, "lookout", _, _),
    do: {"L", "L lookout", "KIRI_CELL=L KIRI_ROLE=lookout claude --agent kiri:kiri-lookout\r"}

  defp line(s, "status", _, _), do: {"S", "S status", "exec kiri --status --socket #{sh_quote(s.socket)}\r"}
  defp line(_, "shell", n, _), do: {nil, "shell #{n + 1}", nil}

  defp n({n, ""}), do: n
  defp n(_), do: 0

  defp agent_cmd(cell) do
    cmds =
      (conf()[:agents] || System.get_env("KIRI_HUB_AGENTS") || "claude")
      |> String.split(",", trim: true)
      |> Enum.map(&String.trim/1)
      |> Enum.reject(&(&1 == ""))

    Enum.at(cmds, cell - 1) || List.last(cmds) || "claude"
  end

  defp shell, do: conf()[:shell] || System.get_env("SHELL") || "/bin/sh"

  # A terminal of this kiri's: its socket, and nothing of the hub's or of
  # the terminal the hub was started in (a kiri started here must not think
  # it is in Ghostty and split Ghostty's window).
  defp env(s) do
    [{"KIRI_SOCKET", s.socket}, {"TERM", "xterm-256color"}, {"COLORTERM", "truecolor"}, {"TERM_PROGRAM", "kiri-hub"}] ++
      for k <- ~w(KIRI_HUB_SOCKET KIRI_HUB_PORT KIRI_HUB_ONCE KIRI_HUB_DIR KIRI_CELL KIRI_ROLE KIRI_AGENT
                  TERM_PROGRAM_VERSION GHOSTTY_RESOURCES_DIR GHOSTTY_BIN_DIR TERM_SESSION_ID MIX_ENV),
          do: {k, false}
  end

  defp sh_quote(text), do: "'" <> String.replace(text, "'", "'\\''") <> "'"
end

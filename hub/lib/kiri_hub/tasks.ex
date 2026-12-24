defmodule KiriHub.Tasks do
  @moduledoc """
  The task manager (#251, #252): my-task-manager's tasks, steps, current
  position and interruption notes, one for the machine, in the hub of
  every kiri (started with it, as `KiriHub.Projects` is). Its panel is on
  `/all` (`KiriHubWeb.TasksPanel`), for the person at this machine only.

  The decisions are `KiriHub.Tasks.State`'s; this process holds the state,
  saves it to `hub-tasks.json` in kiri's state directory (a new file, then
  renamed over the old: a change is saved whole or not at all, and a
  change that is not saved is not made), and tells every page of a change
  (`topic/0`, `{:tasks, view}`). A file that cannot be read is set aside
  (`hub-tasks.json.broken-<time>`), never written over, and the panel says
  so. my-task-manager's database comes in once, while the task manager has
  no task (`import/1`, `KiriHub.Tasks.Import`).

  Ideas past their lifetime (#253) go at the start, before each change and
  each view, and every hour: silently, as in my-task-manager.

  Rest, the interventions and waiting (#254) are `KiriHub.Tasks.Clock`'s:
  this process ticks it every 10 seconds, and when it raises an
  intervention, tells the person with a notification (`osascript`'s
  `display notification`: it shows with no page open) and the pages; the
  answers are the panel's buttons. The rest's two (`:rest`, `:return`) show
  instead in `kiri-notify`'s panel (#266, `hub/native/notify.swift`, built
  by `mix notify.build`), which stays until a button of its is pressed:
  run in a port, its answer goes to `Clock.answer/4` while that
  intervention still shows; answered on the page first (or gone), the port
  closes, and with its standard input the panel. Not built, the
  notification as before. While waiting, it asks every kiri the
  hub follows for its AI sessions waiting for the person (#104).

  The work log (#255, `KiriHub.Tasks.WorkLog`): the segment that counts is
  open here (never saved), and closes into its month's file when what
  counts changes (after each change and tick), after sleep, and when the
  hub stops (`terminate/2`). Its CSV is `csv/2` (`/worklog.csv`), and the
  segments as they are `raw/2` (`/worklog.csv?raw=1`, #257).
  my-task-manager's segments come in once (`import_work/0`).

  The person's operations (`operated/2`): in kiri's screen and to an AI
  (`KiriHub.Kiri.Session`), in the hub's editor and the desk's terminals.
  Each moves the position to the step of the project of that kiri
  (`State.go_to_project/3`), so the work log follows the person between
  projects; the time from `idle_threshold_seconds` after one to the next
  is written as idle (`WorkLog.idle/3`).
  """

  use GenServer

  alias KiriHub.Kiri.{Finder, Session, Watcher}
  alias KiriHub.Tasks.{Clock, Import, State, WorkLog}

  @topic "tasks"
  @every :timer.hours(1)

  @doc "The PubSub topic of the task manager's changes: `{:tasks, view}`."
  def topic, do: @topic

  def start_link(opts), do: GenServer.start_link(__MODULE__, opts, name: Keyword.get(opts, :name, __MODULE__))

  @doc "Whether the hub has the task manager (only the hub of every kiri does)."
  def running?(server \\ __MODULE__), do: GenServer.whereis(server) != nil

  @doc """
  What the panel shows: `%{state, importable, broken, work_importable,
  resting, wait, pending, by_ai, wait_minutes}` (`importable`: there is
  no task and my-task-manager's database is there; `broken`: the file
  set aside, or nil; `work_importable`: its work log is not brought in
  yet and the database is there; `wait`: `%{label}` while waiting;
  `pending`: the intervention showing, `by_ai` when an AI raised it).
  """
  def view(server \\ __MODULE__), do: GenServer.call(server, :view)

  @doc """
  A new task (`State.create/6`; options `from`, the idea it promotes,
  `project` and `tags`): `:ok` or `{:error, why}`.
  """
  def create(title, text, start, opts \\ [], server \\ __MODULE__),
    do: change(server, &State.create(&1, title, text, start, &2, opts))

  @doc "An idea put down (`State.capture/3`)."
  def capture(text, server \\ __MODULE__), do: change(server, &State.capture(&1, text, &2))

  @doc "Switching (`State.switch/4`): `{:ok, :moved | :last}` or `{:error, why}`."
  def switch(note, shown, server \\ __MODULE__), do: change(server, &State.switch(&1, note, shown, &2))

  @doc "Completing the current step (`State.complete/4`)."
  def complete(note, shown, server \\ __MODULE__), do: change(server, &State.complete(&1, note, shown, &2))

  @doc "Moving to a step of the list (`State.select/3`)."
  def select(step, server \\ __MODULE__), do: change(server, &State.select(&1, step, &2))

  @doc "Editing a task's words, and its project and tags when given (`State.edit/6`)."
  def edit(task, title, contents, more, opts \\ [], server \\ __MODULE__),
    do: change(server, fn s, _ -> State.edit(s, task, title, contents, more, opts) end)

  @doc """
  The view sent to `pid` as `{:tasks, view}`, without waiting: for a
  process that the task manager may call (`KiriHub.Kiri.Session`, #256).
  """
  def send_view(pid, server \\ __MODULE__), do: GenServer.cast(server, {:send_view, pid})

  @doc """
  The person operated the kiri of `socket` (working in `cwd`, found from
  the sessions when nil): without waiting, and nothing when the hub has
  no task manager.
  """
  def operated(socket, cwd \\ nil, server \\ __MODULE__), do: GenServer.cast(server, {:operated, socket, cwd})

  @doc "Resting (`Clock.rest/3`)."
  def rest(server \\ __MODULE__), do: timing(server, &Clock.rest/3)

  @doc "Ending the rest (`Clock.wake/3`)."
  def wake(server \\ __MODULE__), do: timing(server, &Clock.wake/3)

  @doc "Waiting (`Clock.wait/6`)."
  def wait(minutes, label, server \\ __MODULE__), do: GenServer.call(server, {:wait, minutes, label}, 15_000)

  @doc "Back to the main work (`Clock.back_to_work/4`)."
  def back(note, shown, server \\ __MODULE__),
    do: timing(server, fn c, s, _ -> Clock.back_to_work(c, s, note, shown) end)

  @doc "An answer to the intervention showing: `:yes` or `:no` (`Clock.answer/4`)."
  def answer(choice, server \\ __MODULE__) when choice in [:yes, :no],
    do: timing(server, &Clock.answer(&1, &2, choice, &3))

  @doc "my-task-manager's data in (`{:ok, tasks}`), only while there is no task."
  def import(server \\ __MODULE__), do: GenServer.call(server, :import, 15_000)

  @doc "my-task-manager's work segments in (`{:ok, segments}`), once."
  def import_work(server \\ __MODULE__), do: GenServer.call(server, :import_work, 15_000)

  @doc "The work log's CSV of the local days `from`..`to` (`Date`s, both in): `{:ok, csv}`."
  def csv(from, to, server \\ __MODULE__), do: GenServer.call(server, {:csv, &WorkLog.csv/4, from, to}, 15_000)

  @doc "The work log's segments as they are (#257), over the local days `from`..`to`: `{:ok, csv}`."
  def raw(from, to, server \\ __MODULE__), do: GenServer.call(server, {:csv, &WorkLog.raw/4, from, to}, 15_000)

  defp change(server, fun), do: GenServer.call(server, {:change, fun})
  defp timing(server, fun), do: GenServer.call(server, {:timing, fun})

  @doc "The AI sessions waiting for the person (#104), in every kiri the hub follows."
  def ai_waiting do
    for %{socket: sock} <- Watcher.sessions(KiriHubWeb.Pick.watcher()),
        [{pid, _}] <- [Registry.lookup(KiriHub.Kiri.Registry, sock)],
        a <- agents(pid),
        a["state"] in ["permission", "reply"],
        into: MapSet.new(),
        do: {sock, a["session_id"] || a["agent_pid"] || a["connection"]}
  catch
    :exit, _ -> MapSet.new()
  end

  defp agents(pid) do
    Session.snapshot(pid).agents || []
  catch
    :exit, _ -> []
  end

  @doc """
  `kiri-notify` (#266), if built (`mix notify.build`) and not turned off
  (`config :kiri_hub, :notify_panel, false`, the tests'): its path, or nil.
  """
  def panel_program do
    exe = Path.join(:code.priv_dir(:kiri_hub), "native/kiri-notify")
    if Application.get_env(:kiri_hub, :notify_panel, true) && File.regular?(exe), do: exe
  end

  @doc "A notification of macOS (`osascript`), with a sound: nothing where there is none."
  def notify(title, text) do
    if exe = System.find_executable("osascript") do
      script = ~s[display notification (item 2 of argv) with title (item 1 of argv) sound name "Glass"]
      args = ["-e", "on run argv", "-e", script, "-e", "end run", title, text]
      Task.start(fn -> System.cmd(exe, args, stderr_to_stdout: true) end)
    end

    :ok
  end

  # Options (the tests'): `:file` (the state's), `:db` (my-task-manager's),
  # `:now` (the time in milliseconds), `:ai` (`ai_waiting/0`), `:notify`
  # (`notify/2`), `:panel` (`panel_program/0`; `false`: none) and `:tick`
  # (the interval; `false`: no ticks, the test sends `:tick`).
  @impl true
  def init(opts) do
    # The open work segment is written when the hub stops.
    Process.flag(:trap_exit, true)
    file = opts[:file] || Path.join(Finder.state_dir(), "hub-tasks.json")
    {state, broken} = load(file)
    now = opts[:now] || fn -> System.os_time(:millisecond) end
    every = Keyword.get(opts, :tick, Clock.interval())
    Process.send_after(self(), :expire, @every)
    if every, do: Process.send_after(self(), :tick, every)

    s = %{
      file: file,
      db: opts[:db] || Import.default_db(),
      state: state,
      broken: broken,
      clock: Clock.new(state, now.()),
      now: now,
      ai: opts[:ai] || (&ai_waiting/0),
      notify: opts[:notify] || (&notify/2),
      panel: Keyword.get_lazy(opts, :panel, &panel_program/0),
      # The rest's intervention in kiri-notify's panel: %{port, kind, buttons, out}.
      asking: nil,
      every: every,
      dir: Path.dirname(file),
      open: nil,
      # The last operation of the person: idle is counted from it.
      last_op: now.()
    }

    {:ok, s |> fresh() |> follow()}
  end

  # The work segment open made the one that should be (#255).
  defp follow(s) do
    now = s.now.()
    want = WorkLog.desired(s.state, s.clock.wait)
    {closed, open} = WorkLog.shift(s.open, want, WorkLog.closing(reference(s), now), now)
    WorkLog.append(s.dir, List.wrap(closed))
    %{s | open: open}
  end

  # The last time known awake: the last tick, or the segment's start if later.
  defp reference(%{open: nil} = s), do: s.clock.last
  defp reference(s), do: max(s.open.start, s.clock.last)

  # The ideas past their lifetime gone, saved and told. Not saved, they are
  # still gone from the view, and go from the file with the next save.
  defp fresh(s) do
    state = State.expire(s.state, State.iso(s.now.()))

    if state == s.state do
      s
    else
      s = %{s | state: state}
      save(s.file, state)
      tell(s)
    end
  end

  defp tell(s) do
    Phoenix.PubSub.broadcast(KiriHub.PubSub, @topic, {:tasks, view_of(s)})
    s
  end

  defp load(file) do
    case File.read(file) do
      {:ok, text} ->
        with {:ok, j} <- Jason.decode(text), {:ok, state} <- State.from_json(j) do
          {state, nil}
        else
          _ ->
            aside = "#{file}.broken-#{System.os_time(:second)}"
            File.rename(file, aside)
            {State.new(), aside}
        end

      {:error, :enoent} ->
        {State.new(), nil}

      {:error, why} ->
        {State.new(), "#{file} (#{:file.format_error(why)})"}
    end
  end

  defp save(file, state) do
    File.mkdir_p(Path.dirname(file))
    tmp = file <> ".tmp"

    with :ok <- File.write(tmp, Jason.encode!(State.to_json(state), pretty: true) <> "\n"),
         :ok <- File.rename(tmp, file) do
      :ok
    else
      {:error, why} -> {:error, "not saved: #{file}: #{:file.format_error(why)}"}
    end
  end

  defp view_of(s) do
    c = s.clock

    %{
      state: s.state,
      importable: s.state.tasks == [] and File.exists?(s.db),
      broken: s.broken,
      work_importable: not s.state.work_imported and File.exists?(s.db),
      resting: State.resting?(s.state),
      wait: c.wait && %{label: c.wait.label},
      pending: c.pending,
      by_ai: c.by_ai,
      wait_minutes: div(Clock.settings(s.state).wait, 60_000)
    }
  end

  # The change saved, then made and told; not saved, not made.
  defp commit(s, state, clock, reply) do
    state = State.remember(state)

    if state == s.state do
      {:reply, reply, asked(tell(follow(%{s | clock: clock})))}
    else
      case save(s.file, state) do
        :ok -> {:reply, reply, asked(tell(follow(%{s | state: state, clock: clock})))}
        {:error, _} = e -> {:reply, e, s}
      end
    end
  end

  @impl true
  def handle_cast({:send_view, pid}, s) do
    send(pid, {:tasks, view_of(s)})
    {:noreply, s}
  end

  def handle_cast({:operated, socket, cwd}, s) do
    now = s.now.()
    WorkLog.append(s.dir, List.wrap(WorkLog.idle(s.last_op, now, idle_threshold(s))))
    s = %{s | last_op: now}
    state = State.go_to_project(s.state, State.project_of(s.state, cwd || cwd_of(socket)), State.iso(now))

    if state == s.state do
      {:noreply, s}
    else
      {:reply, _, s} = commit(s, state, s.clock, :ok)
      {:noreply, s}
    end
  end

  @impl true
  def handle_call(:view, _, s) do
    s = fresh(s)
    {:reply, view_of(s), s}
  end

  def handle_call({:change, fun}, _, s) do
    s = fresh(s)
    now = s.now.()

    case fun.(s.state, State.iso(now)) do
      {:ok, state} -> commit(s, state, Clock.sync(s.clock, state, now), :ok)
      {:ok, state, info} -> commit(s, state, Clock.sync(s.clock, state, now), {:ok, info})
      {:error, _} = e -> {:reply, e, s}
    end
  end

  def handle_call({:timing, fun}, _, s) do
    case fun.(s.clock, s.state, s.now.()) do
      {:ok, clock, state} -> commit(s, state, clock, :ok)
      {:error, _} = e -> {:reply, e, s}
    end
  end

  def handle_call({:wait, minutes, label}, _, s) do
    case Clock.wait(s.clock, s.state, minutes, label, s.now.(), s.ai.()) do
      {:ok, clock, state} -> commit(s, state, clock, :ok)
      {:error, _} = e -> {:reply, e, s}
    end
  end

  def handle_call(:import, _, s) do
    if s.state.tasks != [] do
      {:reply, {:error, "the task manager has tasks already: my-task-manager's come in only before the first"}, s}
    else
      with {:ok, state} <- Import.read(s.db),
           {:ok, segs} <- Import.segments(s.db),
           :ok <- WorkLog.append(s.dir, segs) do
        now = s.now.()
        state = %{State.expire(state, State.iso(now)) | work_imported: true}
        commit(s, state, Clock.sync(s.clock, state, now), {:ok, length(state.tasks)})
      else
        {:error, why} -> {:reply, {:error, "not brought in: #{why}"}, s}
      end
    end
  end

  def handle_call(:import_work, _, s) do
    if s.state.work_imported do
      {:reply, {:error, "my-task-manager's work log came in already"}, s}
    else
      with {:ok, segs} <- Import.segments(s.db),
           :ok <- WorkLog.append(s.dir, segs) do
        commit(s, %{s.state | work_imported: true}, s.clock, {:ok, length(segs)})
      else
        {:error, why} -> {:reply, {:error, "not brought in: #{why}"}, s}
      end
    end
  end

  def handle_call({:csv, make, from, to}, _, s) do
    {lo, hi} = WorkLog.range(from, to)
    {:reply, {:ok, make.(WorkLog.read(s.dir, lo, hi), s.state, from, to)}, s}
  end

  @impl true
  def handle_info(:expire, s) do
    Process.send_after(self(), :expire, @every)
    {:noreply, fresh(s)}
  end

  def handle_info(:tick, s) do
    if s.every, do: Process.send_after(self(), :tick, s.every)
    now = s.now.()
    s = resumed(s, now)
    ai = if s.clock.wait, do: s.ai.(), else: MapSet.new()
    {clock, state, raised} = Clock.tick(s.clock, s.state, now, ai)
    state = State.remember(state)
    if state != s.state, do: save(s.file, state)
    s = asked(follow(%{s | clock: clock, state: state}))

    cond do
      raised in [:rest, :return] and is_binary(s.panel) ->
        {:noreply, tell(ask(s, raised))}

      raised ->
        {text, _, _} = Clock.prompt(raised, clock.by_ai)
        s.notify.("kiri: tasks", text)
        {:noreply, tell(s)}

      true ->
        {:noreply, s}
    end
  end

  # kiri-notify's answer: the button's title, then its end.
  def handle_info({port, {:data, out}}, %{asking: %{port: port} = a} = s),
    do: {:noreply, %{s | asking: %{a | out: a.out <> out}}}

  def handle_info({port, {:exit_status, status}}, %{asking: %{port: port} = a} = s) do
    s = %{s | asking: nil}
    choice = Enum.find_index(a.buttons, &(&1 == String.trim(a.out)))

    if status == 0 and choice != nil and s.clock.pending == a.kind do
      yes_no = Enum.at([:yes, :no], choice)
      {:reply, _, s} = handle_call({:timing, &Clock.answer(&1, &2, yes_no, &3)}, nil, s)
      {:noreply, s}
    else
      {:noreply, s}
    end
  end

  def handle_info(_, s), do: {:noreply, s}

  # The rest's intervention `kind` in kiri-notify's panel.
  defp ask(s, kind) do
    {text, yes, no} = Clock.prompt(kind, false)
    args = ["--title", "kiri: tasks", "--text", text, "--button", yes, "--button", no]
    port = Port.open({:spawn_executable, s.panel}, [:binary, :exit_status, :use_stdio, args: args])
    %{s | asking: %{port: port, kind: kind, buttons: [yes, no], out: ""}}
  rescue
    # (It cannot run: the notification, as without it.)
    _ ->
      {text, _, _} = Clock.prompt(kind, false)
      s.notify.("kiri: tasks", text)
      s
  end

  # The panel gone once its intervention is (answered on the page, or another).
  defp asked(%{asking: %{port: port, kind: kind}, clock: %{pending: pending}} = s) when pending != kind do
    if Port.info(port), do: Port.close(port)
    %{s | asking: nil}
  end

  defp asked(s), do: s

  defp idle_threshold(s), do: State.seconds(s.state, "idle_threshold_seconds", 300) * 1000

  defp cwd_of(socket) do
    Enum.find_value(Watcher.sessions(KiriHubWeb.Pick.watcher()), &(&1.socket == socket && &1.cwd))
  catch
    :exit, _ -> nil
  end

  # After sleep, the open segment closes at the tick before it, and opens again now.
  defp resumed(%{open: nil} = s, _), do: s

  defp resumed(s, now) do
    ref = reference(s)

    if Clock.slept(now - ref) > 0 do
      WorkLog.append(s.dir, List.wrap(WorkLog.close(s.open, ref)))
      %{s | open: %{s.open | start: now}}
    else
      s
    end
  end

  @impl true
  def terminate(_, s) do
    now = s.now.()

    if s.open do
      WorkLog.append(s.dir, List.wrap(WorkLog.close(s.open, WorkLog.closing(reference(s), now))))
    end

    WorkLog.append(s.dir, List.wrap(WorkLog.idle(s.last_op, now, idle_threshold(s))))

    :ok
  catch
    # (A test's clock may be gone first.)
    :exit, _ -> :ok
  end
end

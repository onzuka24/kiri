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
  answers are the panel's buttons. While waiting, it asks every kiri the
  hub follows for its AI sessions waiting for the person (#104).
  """

  use GenServer

  alias KiriHub.Kiri.{Finder, Session, Watcher}
  alias KiriHub.Tasks.{Clock, Import, State}

  @topic "tasks"
  @every :timer.hours(1)

  @doc "The PubSub topic of the task manager's changes: `{:tasks, view}`."
  def topic, do: @topic

  def start_link(opts), do: GenServer.start_link(__MODULE__, opts, name: Keyword.get(opts, :name, __MODULE__))

  @doc "Whether the hub has the task manager (only the hub of every kiri does)."
  def running?(server \\ __MODULE__), do: GenServer.whereis(server) != nil

  @doc """
  What the panel shows: `%{state, importable, broken, resting, wait,
  pending, by_ai, wait_minutes}` (`importable`: there is no task and
  my-task-manager's database is there; `broken`: the file set aside, or
  nil; `wait`: `%{label}` while waiting; `pending`: the intervention
  showing, `by_ai` when an AI raised it).
  """
  def view(server \\ __MODULE__), do: GenServer.call(server, :view)

  @doc "A new task (`State.create/6`; `from`: the idea it promotes): `:ok` or `{:error, why}`."
  def create(title, text, start, from \\ nil, server \\ __MODULE__),
    do: change(server, &State.create(&1, title, text, start, &2, from))

  @doc "An idea put down (`State.capture/3`)."
  def capture(text, server \\ __MODULE__), do: change(server, &State.capture(&1, text, &2))

  @doc "Switching (`State.switch/4`): `{:ok, :moved | :last}` or `{:error, why}`."
  def switch(note, shown, server \\ __MODULE__), do: change(server, &State.switch(&1, note, shown, &2))

  @doc "Completing the current step (`State.complete/4`)."
  def complete(note, shown, server \\ __MODULE__), do: change(server, &State.complete(&1, note, shown, &2))

  @doc "Moving to a step of the list (`State.select/3`)."
  def select(step, server \\ __MODULE__), do: change(server, &State.select(&1, step, &2))

  @doc "Editing a task's words (`State.edit/5`)."
  def edit(task, title, contents, more, server \\ __MODULE__),
    do: change(server, fn s, _ -> State.edit(s, task, title, contents, more) end)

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
  # (`notify/2`) and `:tick` (the interval; `false`: no ticks, the test
  # sends `:tick`).
  @impl true
  def init(opts) do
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
      every: every
    }

    {:ok, fresh(s)}
  end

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
      resting: State.resting?(s.state),
      wait: c.wait && %{label: c.wait.label},
      pending: c.pending,
      by_ai: c.by_ai,
      wait_minutes: div(Clock.settings(s.state).wait, 60_000)
    }
  end

  # The change saved, then made and told; not saved, not made.
  defp commit(s, state, clock, reply) do
    if state == s.state do
      {:reply, reply, tell(%{s | clock: clock})}
    else
      case save(s.file, state) do
        :ok -> {:reply, reply, tell(%{s | state: state, clock: clock})}
        {:error, _} = e -> {:reply, e, s}
      end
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
      case Import.read(s.db) do
        {:ok, state} ->
          now = s.now.()
          state = State.expire(state, State.iso(now))
          commit(s, state, Clock.sync(s.clock, state, now), {:ok, length(state.tasks)})

        {:error, _} = e ->
          {:reply, e, s}
      end
    end
  end

  @impl true
  def handle_info(:expire, s) do
    Process.send_after(self(), :expire, @every)
    {:noreply, fresh(s)}
  end

  def handle_info(:tick, s) do
    if s.every, do: Process.send_after(self(), :tick, s.every)
    ai = if s.clock.wait, do: s.ai.(), else: MapSet.new()
    {clock, state, raised} = Clock.tick(s.clock, s.state, s.now.(), ai)
    if state != s.state, do: save(s.file, state)
    s = %{s | clock: clock, state: state}

    if raised do
      {text, _, _} = Clock.prompt(raised, clock.by_ai)
      s.notify.("kiri: tasks", text)
      {:noreply, tell(s)}
    else
      {:noreply, s}
    end
  end

  def handle_info(_, s), do: {:noreply, s}
end

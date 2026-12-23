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
  """

  use GenServer

  alias KiriHub.Kiri.Finder
  alias KiriHub.Tasks.{Import, State}

  @topic "tasks"
  @every :timer.hours(1)

  @doc "The PubSub topic of the task manager's changes: `{:tasks, view}`."
  def topic, do: @topic

  def start_link(opts), do: GenServer.start_link(__MODULE__, opts, name: Keyword.get(opts, :name, __MODULE__))

  @doc "Whether the hub has the task manager (only the hub of every kiri does)."
  def running?(server \\ __MODULE__), do: GenServer.whereis(server) != nil

  @doc """
  What the panel shows: `%{state, importable, broken}` (`importable`: there
  is no task and my-task-manager's database is there; `broken`: the file
  set aside, or nil).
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

  @doc "my-task-manager's data in (`{:ok, tasks}`), only while there is no task."
  def import(server \\ __MODULE__), do: GenServer.call(server, :import, 15_000)

  defp change(server, fun), do: GenServer.call(server, {:change, fun})

  # Options (the tests'): `:file` (the state's) and `:db` (my-task-manager's).
  @impl true
  def init(opts) do
    file = opts[:file] || Path.join(Finder.state_dir(), "hub-tasks.json")
    {state, broken} = load(file)
    Process.send_after(self(), :expire, @every)
    {:ok, fresh(%{file: file, db: opts[:db] || Import.default_db(), state: state, broken: broken})}
  end

  # The ideas past their lifetime gone, saved and told. Not saved, they are
  # still gone from the view, and go from the file with the next save.
  defp fresh(s) do
    state = State.expire(s.state, State.now())

    if state == s.state do
      s
    else
      s = %{s | state: state}
      save(s.file, state)
      Phoenix.PubSub.broadcast(KiriHub.PubSub, @topic, {:tasks, view_of(s)})
      s
    end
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
    %{state: s.state, importable: s.state.tasks == [] and File.exists?(s.db), broken: s.broken}
  end

  # The change saved, then made and told; not saved, not made.
  defp commit(s, state, reply) do
    case save(s.file, state) do
      :ok ->
        s = %{s | state: state}
        Phoenix.PubSub.broadcast(KiriHub.PubSub, @topic, {:tasks, view_of(s)})
        {:reply, reply, s}

      {:error, _} = e ->
        {:reply, e, s}
    end
  end

  @impl true
  def handle_call(:view, _, s) do
    s = fresh(s)
    {:reply, view_of(s), s}
  end

  def handle_call({:change, fun}, _, s) do
    s = fresh(s)

    case fun.(s.state, State.now()) do
      {:ok, state} -> commit(s, state, :ok)
      {:ok, state, info} -> commit(s, state, {:ok, info})
      {:error, _} = e -> {:reply, e, s}
    end
  end

  def handle_call(:import, _, s) do
    if s.state.tasks != [] do
      {:reply, {:error, "the task manager has tasks already: my-task-manager's come in only before the first"}, s}
    else
      case Import.read(s.db) do
        {:ok, state} -> commit(s, State.expire(state, State.now()), {:ok, length(state.tasks)})
        {:error, _} = e -> {:reply, e, s}
      end
    end
  end

  @impl true
  def handle_info(:expire, s) do
    Process.send_after(self(), :expire, @every)
    {:noreply, fresh(s)}
  end

  def handle_info(_, s), do: {:noreply, s}
end

defmodule KiriHub.Tasks.State do
  @moduledoc """
  The task manager's state and its decisions (#252, #251), as pure
  functions: `KiriHub.Tasks` holds one and saves it. It replaces
  my-task-manager, whose rules it keeps:

  - A task is an ordered list of steps (one line, one step), never empty.
    Nothing is deleted or reordered: a task is edited in its words only.
  - The current position (`here`) is one step, active or not (the rest of
    #254 makes it inactive), or none (not started). `since` is when it
    last became active: moving while active keeps it.
  - Switching notes where one stopped (the interruption note) and moves to
    the next step of the same task; from the last step it stays.
    Completing marks the step done and stays: where to go next is chosen
    in the list. Completion never follows from moving, nor moving from it.
  - The note field tells three things apart (`note_edit/2`): left as shown
    (the note stays), emptied (the note goes), written.
  - The list shows every task but those whose steps are all done, unless
    the current position is in it (`visible/1`).
  - An idea (#253) is one line put down to let it go: it touches nothing
    else, shows only at the end of the list (the newest first, no count,
    no age), becomes a task (promoted: it goes in the same change) or goes
    silently once its lifetime (`idea_lifetime_seconds`, 14 days) is past
    (`expire/2`). It is never edited, reordered or deleted by hand.
  - Settings are strings of seconds (my-task-manager's `setting` table);
    a value missing, not a whole number or not positive is the default.
  - A task may belong to a project (#256): a directory, chosen when it is
    made or edited, or none. The position stays one; each project keeps
    the step of its tasks it was last on (`places`, `remember/1`), which
    the status cells of its kiri show (`line_for/2`).
  - A task has two tags (`tags`, free text, one line each, empty when
    unset) for the reports of the work log: the CSV's last two columns.

  Times are UTC ISO 8601 strings with milliseconds, as my-task-manager
  wrote them (its data comes in as it is, `KiriHub.Tasks.Import`).
  """

  @type step :: %{id: String.t(), content: String.t(), done: String.t() | nil, note: String.t() | nil}
  @type task :: %{
          id: String.t(),
          title: String.t(),
          steps: [step],
          project: String.t() | nil,
          tags: [String.t()]
        }
  @type here :: %{task: String.t(), step: String.t(), active: boolean, since: String.t()}
  @type idea :: %{id: String.t(), content: String.t(), created: String.t()}
  @type t :: %{
          tasks: [task],
          here: here | nil,
          ideas: [idea],
          settings: %{String.t() => String.t()},
          work_imported: boolean,
          places: %{String.t() => String.t()}
        }

  @idea_lifetime 14 * 24 * 60 * 60

  def new, do: %{tasks: [], here: nil, ideas: [], settings: %{}, work_imported: false, places: %{}}

  @tag_max 100

  @doc """
  The two tags as the state keeps them: one line each (runs of whitespace
  one space), empty when unset. `{:ok, tags}`, or `{:error, why}` when
  one is longer than #{@tag_max} characters.
  """
  def tags(given) do
    tags = clean_tags(given)

    if Enum.any?(tags, &(String.length(&1) > @tag_max)),
      do: {:error, "a tag is at most #{@tag_max} characters"},
      else: {:ok, tags}
  end

  defp clean_tags(given) do
    for i <- 0..1 do
      case given |> List.wrap() |> Enum.at(i) do
        t when is_binary(t) -> t |> String.replace(~r/\s+/u, " ") |> String.trim()
        _ -> ""
      end
    end
  end

  @doc "The tags given to tasks so far, for each of the two (to choose from again)."
  def tags_used(s) do
    for i <- 0..1 do
      s.tasks |> Enum.map(&Enum.at(&1.tags, i)) |> Enum.reject(&(&1 in [nil, ""])) |> Enum.uniq() |> Enum.sort()
    end
  end

  @doc "A project as the state keeps it: a directory without a trailing slash, or nil."
  def project(dir) do
    case String.trim(to_string(dir || "")) do
      "" -> nil
      d -> Path.expand(d)
    end
  end

  @doc "The projects' places: the current step remembered for its task's project, if it has one."
  def remember(%{here: %{task: t, step: st}} = s) do
    case find_task(s, t) do
      {_, %{project: p}} when is_binary(p) -> %{s | places: Map.put(s.places, p, st)}
      _ -> s
    end
  end

  def remember(s), do: s

  @doc """
  The project of a kiri working in `cwd`: the deepest one of the tasks'
  that is `cwd` or holds it, or nil.
  """
  def project_of(s, cwd) when is_binary(cwd) do
    cwd = Path.expand(cwd)

    s.tasks
    |> Enum.map(& &1.project)
    |> Enum.filter(&(is_binary(&1) and (cwd == &1 or String.starts_with?(cwd, String.trim_trailing(&1, "/") <> "/"))))
    |> Enum.max_by(&String.length/1, fn -> nil end)
  end

  def project_of(_, _), do: nil

  @doc """
  Where a project is (#256): the current step if it is in one of its tasks,
  else the one its tasks were last on: `%{task, step, n, m}`, or nil.
  """
  def place(s, project) do
    here = current(s)

    cond do
      project == nil -> nil
      here != nil and here.task.project == project -> here
      true -> at(s, Map.get(s.places, project), project)
    end
  end

  defp at(_, nil, _), do: nil

  defp at(s, step_id, project) do
    Enum.find_value(s.tasks, fn t ->
      n = t.project == project && Enum.find_index(t.steps, &(&1.id == step_id))
      if is_integer(n), do: %{task: t, step: Enum.at(t.steps, n), n: n + 1, m: length(t.steps)}
    end)
  end

  @doc """
  The position moved by the person's operation in a kiri of `project`: to
  the step that project was last on, unless the position is already in
  one of its tasks, or there is none, or it is not active (not started,
  resting), or the project has no remembered step. No note is written.
  """
  def go_to_project(s, project, now) do
    here = current(s)

    with true <- project != nil and here != nil and s.here.active and here.task.project != project,
         %{step: st} <- at(s, Map.get(s.places, project), project),
         {:ok, s} <- select(s, st.id, now) do
      s
    else
      _ -> s
    end
  end

  @doc "What the status cells of a kiri in `cwd` show (#256): `task ▸ step`, or nil."
  def line_for(s, cwd) do
    case place(s, project_of(s, cwd)) do
      nil -> nil
      %{task: t, step: st} -> String.slice(t.title <> " ▸ " <> st.content, 0, 200)
    end
  end

  @doc "A setting in seconds: its value when a positive whole number, else `default`."
  def seconds(s, key, default) do
    case Integer.parse(String.trim(to_string(s.settings[key] || ""))) do
      {n, ""} when n > 0 -> n
      _ -> default
    end
  end

  @doc "The ideas, the newest first."
  def ideas(s), do: Enum.sort_by(s.ideas, &ms(&1.created), :desc)

  @doc "An idea put down (one line; nothing else changes)."
  def capture(s, text, now) do
    case text |> to_string() |> String.replace(~r/\s+/, " ") |> String.trim() do
      "" -> {:error, "nothing to put down: write the idea in one line"}
      t -> {:ok, %{s | ideas: s.ideas ++ [%{id: id(), content: t, created: now}]}}
    end
  end

  @doc "The ideas whose lifetime is past (strictly after: not yet at the very moment) gone."
  def expire(s, now) do
    life = seconds(s, "idea_lifetime_seconds", @idea_lifetime) * 1000
    t = ms(now)
    %{s | ideas: Enum.reject(s.ideas, &(t > (ms(&1.created) || t) + life))}
  end

  @doc "A time in milliseconds since the epoch, or nil when it is not one."
  def ms(time) do
    case DateTime.from_iso8601(to_string(time)) do
      {:ok, dt, _} -> DateTime.to_unix(dt, :millisecond)
      _ -> nil
    end
  end

  @doc "Milliseconds since the epoch, as the state writes times."
  def iso(ms), do: ms |> DateTime.from_unix!(:millisecond) |> DateTime.to_iso8601()

  @doc "Whether the position is kept but inactive: resting (#254)."
  def resting?(s), do: s.here != nil and not s.here.active

  @doc "Resting: the position kept, inactive (continuous work is not counted)."
  def rest(%{here: %{} = here} = s), do: %{s | here: %{here | active: false}}

  @doc "Active again from `now`: continuous work counted from then."
  def wake(%{here: %{} = here} = s, now), do: %{s | here: %{here | active: true, since: now}}

  @doc "The note field put on the current step (no step: nothing changes)."
  def note(s, text, shown) do
    case noted(s, text, shown) do
      {:ok, s, _, _} -> s
      _ -> s
    end
  end

  @doc "Now, as the state writes times."
  def now, do: DateTime.utc_now() |> DateTime.truncate(:millisecond) |> DateTime.to_iso8601()

  @doc "A new id (random: the ones my-task-manager made are UUID v7, and they stay)."
  def id, do: Base.encode16(:crypto.strong_rand_bytes(16), case: :lower)

  @doc "Lines of a text box: one a step, the blank ones left out."
  def lines(text), do: (text || "") |> String.split("\n") |> Enum.map(&String.trim/1) |> Enum.reject(&(&1 == ""))

  @doc """
  What the note field says, given the note it showed: `:keep` (left as it
  was), `:clear` (emptied) or `{:write, note}`.
  """
  def note_edit(text, shown) do
    t = String.trim(text || "")

    cond do
      t == String.trim(shown || "") -> :keep
      t == "" -> :clear
      true -> {:write, t}
    end
  end

  @doc "The current step: `%{task, step, n, m}` (step `n` of `m`), or nil when not started."
  def current(%{here: nil}), do: nil

  def current(s) do
    with {_, task} <- find_task(s, s.here.task),
         n when is_integer(n) <- Enum.find_index(task.steps, &(&1.id == s.here.step)) do
      %{task: task, step: Enum.at(task.steps, n), n: n + 1, m: length(task.steps)}
    else
      _ -> nil
    end
  end

  @doc "The tasks the list shows."
  def visible(s) do
    here = s.here && s.here.task
    Enum.filter(s.tasks, &(not Enum.all?(&1.steps, fn st -> st.done end) or &1.id == here))
  end

  @doc """
  A new task from a title and its steps' lines; with `start`, the position
  moves to its first step. Options: `from`, an idea promoted (it goes, if
  it is still there); `project`, the task's project (#256); `tags`, its
  two tags.
  """
  def create(s, title, text, start, now, opts \\ []) do
    title = String.trim(title || "")
    steps = lines(text)
    from = opts[:from]

    cond do
      title == "" ->
        {:error, "a task needs a title"}

      steps == [] ->
        {:error, "a task needs a step: one line, one step"}

      match?({:error, _}, tags(opts[:tags])) ->
        tags(opts[:tags])

      true ->
        {:ok, tags} = tags(opts[:tags])
        steps = Enum.map(steps, &%{id: id(), content: &1, done: nil, note: nil})
        task = %{id: id(), title: title, steps: steps, project: project(opts[:project]), tags: tags}
        s = %{s | tasks: s.tasks ++ [task], ideas: Enum.reject(s.ideas, &(from != nil and &1.id == from))}
        if start, do: select(s, hd(task.steps).id, now), else: {:ok, s}
    end
  end

  @doc """
  Switching: the note of the step left, then the next step of the same
  task. `{:ok, s, :moved}`, or `{:ok, s, :last}` from the last step (the
  note is kept, the position stays).
  """
  def switch(s, text, shown, now) do
    with {:ok, s, task, i} <- noted(s, text, shown) do
      case Enum.at(task.steps, i + 1) do
        nil -> {:ok, s, :last}
        next -> {:ok, %{s | here: move(s.here, task.id, next.id, now)}, :moved}
      end
    end
  end

  @doc "Completing the current step: its note, then done. The position stays."
  def complete(s, text, shown, now) do
    with {:ok, s, task, i} <- noted(s, text, shown) do
      {:ok, put_task(s, update_step(task, i, &%{&1 | done: &1.done || now}))}
    end
  end

  @doc "The position moved to a step of the list (active from now if it was not)."
  def select(s, step_id, now) do
    case Enum.find(s.tasks, fn t -> Enum.any?(t.steps, &(&1.id == step_id)) end) do
      nil -> {:error, "that step is gone"}
      task -> {:ok, %{s | here: move(s.here, task.id, step_id, now)}}
    end
  end

  @doc """
  Editing a task's words: its title, its steps' contents (`%{step id =>
  content}`) and steps added at its end (lines). A step is not emptied:
  steps are not deleted. The position, completion and notes stay.
  Options: `project` (#256; nil or "": none) and `tags`, each changed only
  when given.
  """
  def edit(s, task_id, title, contents, more, opts \\ []) do
    title = String.trim(title || "")
    contents = Map.new(contents || %{}, fn {k, v} -> {k, String.trim(v || "")} end)

    with {_, task} <- find_task(s, task_id) || {:error, "that task is gone"},
         true <- title != "" || {:error, "a task needs a title"},
         false <-
           Enum.any?(task.steps, &(Map.get(contents, &1.id) == "")) &&
             {:error, "a step cannot be emptied (steps are not deleted)"},
         {:ok, tags} <- if(Keyword.has_key?(opts, :tags), do: tags(opts[:tags]), else: {:ok, task.tags}) do
      steps = Enum.map(task.steps, &%{&1 | content: Map.get(contents, &1.id, &1.content)})
      added = Enum.map(lines(more), &%{id: id(), content: &1, done: nil, note: nil})
      project = if Keyword.has_key?(opts, :project), do: project(opts[:project]), else: task.project
      {:ok, put_task(s, %{task | title: title, steps: steps ++ added, project: project, tags: tags})}
    end
  end

  # The note field put on the current step: the state, its task and the step's index.
  defp noted(s, text, shown) do
    case current(s) do
      nil ->
        {:error, "there is no current step"}

      %{task: task, n: n} ->
        task =
          case note_edit(text, shown) do
            :keep -> task
            :clear -> update_step(task, n - 1, &%{&1 | note: nil})
            {:write, note} -> update_step(task, n - 1, &%{&1 | note: note})
          end

        {:ok, put_task(s, task), task, n - 1}
    end
  end

  defp move(%{active: true} = here, task, step, _now), do: %{here | task: task, step: step}
  defp move(_, task, step, now), do: %{task: task, step: step, active: true, since: now}

  defp find_task(s, id) do
    Enum.find_value(Enum.with_index(s.tasks), fn {t, i} -> t.id == id && {i, t} end)
  end

  defp put_task(s, task), do: %{s | tasks: Enum.map(s.tasks, &if(&1.id == task.id, do: task, else: &1))}

  defp update_step(task, i, fun), do: %{task | steps: List.update_at(task.steps, i, fun)}

  @doc "The state as JSON terms (the file's)."
  def to_json(s) do
    %{
      "version" => 1,
      "tasks" =>
        Enum.map(s.tasks, fn t ->
          %{
            "id" => t.id,
            "title" => t.title,
            "project" => t.project,
            "tags" => t.tags,
            "steps" =>
              Enum.map(t.steps, &%{"id" => &1.id, "content" => &1.content, "done" => &1.done, "note" => &1.note})
          }
        end),
      "here" =>
        s.here && %{"task" => s.here.task, "step" => s.here.step, "active" => s.here.active, "since" => s.here.since},
      "ideas" => Enum.map(s.ideas, &%{"id" => &1.id, "content" => &1.content, "created" => &1.created}),
      "settings" => s.settings,
      "work_imported" => s.work_imported,
      "places" => s.places
    }
  end

  @doc "The state from the file's JSON terms: `{:ok, s}`, or `:error` when they are not one."
  def from_json(%{"tasks" => tasks} = j) when is_list(tasks) do
    s = %{
      tasks: Enum.map(tasks, &task_of/1),
      here: here_of(j["here"]),
      ideas: Enum.map(j["ideas"] || [], &%{id: &1["id"], content: &1["content"], created: &1["created"]}),
      settings: Map.new(j["settings"] || %{}, fn {k, v} -> {to_string(k), to_string(v)} end),
      work_imported: j["work_imported"] == true,
      places: for({k, v} when is_binary(k) and is_binary(v) <- j["places"] || %{}, into: %{}, do: {k, v})
    }

    if Enum.all?(s.tasks, &(&1.steps != [])), do: {:ok, s}, else: :error
  rescue
    _ -> :error
  end

  def from_json(_), do: :error

  defp task_of(%{"id" => id, "title" => title, "steps" => steps} = j) when is_binary(id) and is_binary(title) do
    %{
      id: id,
      title: title,
      project: if(is_binary(j["project"]), do: j["project"]),
      tags: clean_tags(j["tags"]),
      steps:
        Enum.map(steps, fn %{"id" => sid, "content" => c} = st when is_binary(sid) and is_binary(c) ->
          %{id: sid, content: c, done: st["done"], note: st["note"]}
        end)
    }
  end

  defp here_of(%{"task" => t, "step" => st} = h) when is_binary(t) and is_binary(st),
    do: %{task: t, step: st, active: h["active"] == true, since: h["since"] || now()}

  defp here_of(_), do: nil
end

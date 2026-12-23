defmodule KiriHub.Tasks.Import do
  @moduledoc """
  my-task-manager's data, read once into the task manager (#252): its
  tasks, steps (with their completion and interruption notes), current
  position, ideas and settings, ids and times as they were. Its database is SQLite;
  the hub reads it with the `sqlite3` command (no SQLite library in the
  hub), with `PRAGMA query_only` as my-task-manager's own export script
  does: it may be read while my-task-manager runs. Its switch records are
  left (nothing shows them). Its work segments (#255, `segments/1`) come
  in once too, with the tasks or by themselves (the tasks may have come
  before the work log was made).
  """

  @doc "Where my-task-manager keeps its database."
  def default_db do
    Path.join([
      System.user_home() || "~",
      "Library",
      "Application Support",
      "dev.onzuka.mytaskmanager",
      "state.sqlite3"
    ])
  end

  @doc "The state of the database at `db`: `{:ok, state}` or `{:error, why}`."
  def read(db) do
    with true <- File.exists?(db) || {:error, "no my-task-manager database at #{db}"},
         sqlite when is_binary(sqlite) <- System.find_executable("sqlite3") || {:error, "sqlite3 is not on PATH"},
         {:ok, tasks} <- query(sqlite, db, "SELECT id, title FROM task ORDER BY id"),
         {:ok, steps} <-
           query(
             sqlite,
             db,
             "SELECT id, task_id, content, completed_at, interruption_note FROM step ORDER BY task_id, ordinal"
           ),
         {:ok, here} <- query(sqlite, db, "SELECT task_id, step_id, is_active, activated_at FROM current_position"),
         {:ok, ideas} <- query(sqlite, db, "SELECT id, content, created_at FROM idea ORDER BY created_at") do
      by_task = Enum.group_by(steps, & &1["task_id"])

      tasks =
        for t <- tasks, (st = by_task[t["id"]] || []) != [] do
          steps =
            Enum.map(
              st,
              &%{id: &1["id"], content: &1["content"], done: &1["completed_at"], note: &1["interruption_note"]}
            )

          %{id: t["id"], title: t["title"], steps: steps, project: nil, tags: ["", ""]}
        end

      known = MapSet.new(for t <- tasks, st <- t.steps, do: {t.id, st.id})

      here =
        case here do
          [h] ->
            if MapSet.member?(known, {h["task_id"], h["step_id"]}),
              do: %{task: h["task_id"], step: h["step_id"], active: h["is_active"] == 1, since: h["activated_at"]}

          _ ->
            nil
        end

      # (A database older than the settings has none.)
      settings =
        case query(sqlite, db, "SELECT key, value FROM setting") do
          {:ok, rows} -> Map.new(rows, &{to_string(&1["key"]), to_string(&1["value"])})
          _ -> %{}
        end

      {:ok,
       %{
         tasks: tasks,
         here: here,
         ideas: Enum.map(ideas, &%{id: &1["id"], content: &1["content"], created: &1["created_at"]}),
         settings: settings,
         work_imported: false,
         places: %{}
       }}
    end
  end

  @doc """
  The work segments of the database at `db` (`KiriHub.Tasks.WorkLog`'s,
  times in ms): `{:ok, segments}` (none for a database older than the
  work log) or `{:error, why}`.
  """
  def segments(db) do
    with true <- File.exists?(db) || {:error, "no my-task-manager database at #{db}"},
         sqlite when is_binary(sqlite) <- System.find_executable("sqlite3") || {:error, "sqlite3 is not on PATH"} do
      sql = "SELECT kind, task_id, step_id, label, started_at, ended_at FROM work_segment ORDER BY started_at"

      case query(sqlite, db, sql) do
        {:ok, rows} ->
          {:ok,
           for r <- rows,
               a = KiriHub.Tasks.State.ms(r["started_at"]),
               b = KiriHub.Tasks.State.ms(r["ended_at"]),
               r["kind"] in ["step", "wait"] and b > a do
             %{kind: r["kind"], task: r["task_id"], step: r["step_id"], label: r["label"], start: a, end: b}
           end}

        {:error, "sqlite3 failed: " <> why} ->
          if why =~ "no such table", do: {:ok, []}, else: {:error, "sqlite3 failed: " <> why}

        e ->
          e
      end
    end
  end

  defp query(sqlite, db, sql) do
    case System.cmd(sqlite, ["-json", "-cmd", "PRAGMA query_only = 1", db, sql], stderr_to_stdout: true) do
      {out, 0} ->
        case String.trim(out) do
          "" ->
            {:ok, []}

          text ->
            case Jason.decode(text) do
              {:ok, rows} when is_list(rows) -> {:ok, rows}
              _ -> {:error, "sqlite3 said: #{String.slice(text, 0, 200)}"}
            end
        end

      {out, _} ->
        {:error, "sqlite3 failed: #{String.trim(out)}"}
    end
  end
end

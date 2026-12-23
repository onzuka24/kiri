defmodule KiriHub.Tasks.WorkLog do
  @moduledoc """
  The work log (#255): the time the current position was active, step by
  step, for reports of work hours, and its CSV. A reference, light rather
  than exact, as my-task-manager's was:

  - Only active time counts: not resting, not asleep, not before a step is
    current, not while the hub is down. Being away without resting counts.
  - While waiting (#254) and on the task waited from, the time is the
    wait's (a row of its own, "待機: <what>"), not the step's; on another
    task meanwhile, that step's.
  - A segment is written when it closes: when the position moves, a rest
    or a wait begins or ends, after sleep (it closes at the tick before
    the sleep, and a new one opens), and when the hub stops. Nothing is
    written on a timer, so the segment open when the hub dies is lost, and
    the open one is not in the CSV.
  - The segments are lines of JSON, a file a month by their start (UTC):
    `hub-work-YYYY-MM.jsonl` next to `hub-tasks.json` (no SQLite, #251).

  The CSV is my-task-manager's export (`scripts/export-work-log.sh`):
  UTF-8 with a BOM (for Excel), `日付,タスク,ステップ番号,ステップ,分`, a
  row a local day and step, segments split at local midnight, minutes with
  2 decimals, task and step words as they are now. Its rows end with CRLF.
  After them come the task's two tags, free text for the reports at work:
  `タグ1,タグ2` (empty when unset; the columns before stay where they were).

  The decisions are pure (`desired/2`, `shift/4`, `csv/5`); the local time
  comes from the OS (`:calendar`), or from the tests (`tz`).
  """

  alias KiriHub.Tasks.{Clock, State}

  @doc "The segment that should be open: `%{kind, task, step, label}`, or nil when nothing counts."
  def desired(%{here: %{active: true, task: t, step: st}}, wait) do
    if wait != nil and wait.task == t,
      do: %{kind: "wait", task: t, step: nil, label: wait.label},
      else: %{kind: "step", task: t, step: st, label: nil}
  end

  def desired(_, _), do: nil

  @doc "When to close: at `reference` (the tick before) after sleep, else now."
  def closing(reference, now), do: if(Clock.slept(now - reference) > 0, do: reference, else: now)

  @doc """
  The open segment (`%{seg, start}` or nil) made the wanted one: `{closed,
  open}`. The same kind stays open; another closes at `ended` (written if
  longer than nothing) and the wanted one opens at `now`.
  """
  def shift(open, want, ended, now) do
    if open != nil and open.seg == want,
      do: {nil, open},
      else: {close(open, ended), want && %{seg: want, start: now}}
  end

  @doc "A closed segment (`%{kind, task, step, label, start, end}`), or nil when it is empty."
  def close(nil, _), do: nil
  def close(open, ended), do: if(ended > open.start, do: Map.merge(open.seg, %{start: open.start, end: ended}))

  @doc "The file of the segments that start in the month of `ms`."
  def file(dir, ms) do
    %{year: y, month: m} = DateTime.from_unix!(ms, :millisecond)
    Path.join(dir, "hub-work-#{y}-#{String.pad_leading("#{m}", 2, "0")}.jsonl")
  end

  @doc "Segments written, each to its month's file."
  def append(_dir, []), do: :ok

  def append(dir, segs) do
    File.mkdir_p(dir)

    segs
    |> Enum.group_by(&file(dir, &1.start))
    |> Enum.reduce(:ok, fn {path, list}, acc ->
      lines = Enum.map(list, &[Jason.encode!(to_json(&1)), "\n"])
      if File.write(path, lines, [:append]) == :ok, do: acc, else: {:error, path}
    end)
  end

  defp to_json(s) do
    %{
      "id" => State.id(),
      "kind" => s.kind,
      "task" => s.task,
      "step" => s.step,
      "label" => s.label,
      "start" => State.iso(s.start),
      "end" => State.iso(s.end)
    }
  end

  @doc "The segments that overlap `lo`..`hi` (ms); a segment of a month before may run into the range."
  def read(dir, lo, hi) do
    months(lo - 31 * 86_400_000, hi)
    |> Enum.flat_map(fn ms -> lines(file(dir, ms)) end)
    |> Enum.filter(&(&1.end > lo and &1.start < hi))
  end

  defp months(from, to) do
    %{year: y, month: m} = DateTime.from_unix!(from, :millisecond)
    first = DateTime.to_unix(DateTime.new!(Date.new!(y, m, 1), ~T[00:00:00]), :millisecond)

    Stream.iterate(first, fn ms ->
      %{year: y, month: m} = DateTime.from_unix!(ms, :millisecond)
      {y, m} = if m == 12, do: {y + 1, 1}, else: {y, m + 1}
      DateTime.to_unix(DateTime.new!(Date.new!(y, m, 1), ~T[00:00:00]), :millisecond)
    end)
    |> Enum.take_while(&(&1 <= to))
  end

  defp lines(path) do
    case File.read(path) do
      {:ok, text} ->
        for line <- String.split(text, "\n", trim: true), {:ok, j} <- [Jason.decode(line)], seg = of_json(j), do: seg

      _ ->
        []
    end
  end

  defp of_json(%{"kind" => k, "task" => t, "start" => s, "end" => e} = j) when k in ["step", "wait"] do
    with a when is_integer(a) <- State.ms(s), b when is_integer(b) <- State.ms(e) do
      %{kind: k, task: t, step: j["step"], label: j["label"], start: a, end: b}
    end
  end

  defp of_json(_), do: nil

  @doc "The OS's local time: the local day of a time, and the time of a local day's midnight."
  def local do
    %{
      day: fn ms ->
        {{y, m, d}, _} = :calendar.universal_time_to_local_time(erl(ms))
        Date.new!(y, m, d)
      end,
      midnight: fn date ->
        # A midnight a change of the clock skips: 1 o'clock.
        utc(date, {0, 0, 0}) || utc(date, {1, 0, 0}) || ms({Date.to_erl(date), {0, 0, 0}})
      end
    }
  end

  defp utc(date, time) do
    case :calendar.local_time_to_universal_time_dst({Date.to_erl(date), time}) do
      [utc | _] -> ms(utc)
      [] -> nil
    end
  end

  defp erl(ms), do: :calendar.gregorian_seconds_to_datetime(div(ms, 1000) + 62_167_219_200)
  defp ms(erl), do: (:calendar.datetime_to_gregorian_seconds(erl) - 62_167_219_200) * 1000

  @doc "The time `from`..`to` (local days, both in) covers: `{lo, hi}` in ms."
  def range(from, to, tz \\ local()), do: {tz.midnight.(from), tz.midnight.(Date.add(to, 1))}

  @doc "The CSV of the segments over the local days `from`..`to` (both in), with the words of `state`."
  def csv(segs, state, from, to, tz \\ local()) do
    {lo, hi} = range(from, to, tz)
    tasks = Map.new(state.tasks, &{&1.id, &1})

    rows =
      for seg <- segs,
          s = max(seg.start, lo),
          e = min(seg.end, hi),
          e > s,
          {day, ms} <- split(s, e, tz),
          reduce: %{} do
        acc -> Map.update(acc, {day, seg.task, seg.kind, seg.step, seg.label}, ms, &(&1 + ms))
      end
      |> Enum.flat_map(fn {{day, task, kind, step, label}, ms} ->
        case tasks[task] do
          nil -> []
          t -> [row(day, t, kind, step, label, ms)]
        end
      end)
      |> Enum.sort_by(& &1.order)
      |> Enum.map(&line(&1.cells))

    head = ["日付", "タスク", "ステップ番号", "ステップ", "分", "タグ1", "タグ2"]
    IO.iodata_to_binary(["\uFEFF", line(head) | rows])
  end

  # A segment split at local midnights: `[{day, ms}]`.
  defp split(s, e, tz) do
    day = tz.day.(s)
    next = tz.midnight.(Date.add(day, 1))
    if e <= next, do: [{day, e - s}], else: [{day, next - s} | split(next, e, tz)]
  end

  defp row(day, task, kind, step, label, ms) do
    i = Enum.find_index(task.steps, &(&1.id == step))

    {n, words} =
      case kind do
        "step" -> {i && i + 1, i && Enum.at(task.steps, i).content}
        _ -> {nil, if(label in [nil, ""], do: "待機", else: "待機: " <> label)}
      end

    minutes = :erlang.float_to_binary(ms / 60_000, decimals: 2)

    %{
      order: {Date.to_iso8601(day), task.title, task.id, kind == "wait", n || 0, label || ""},
      cells:
        [Date.to_iso8601(day), task.title, if(n, do: "#{n}", else: ""), words || "", minutes] ++
          Enum.map(0..1, &(Enum.at(task[:tags] || [], &1) || ""))
    }
  end

  defp line(cells), do: [Enum.map_join(cells, ",", &cell/1), "\r\n"]

  defp cell(text) do
    if String.contains?(text, [",", "\"", "\n", "\r"]),
      do: "\"" <> String.replace(text, "\"", "\"\"") <> "\"",
      else: text
  end
end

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
  After them come the idle minutes and the task's two tags (the columns
  before stay where they were): `無操作分,タグ1,タグ2`.

  - Idle: the person's operations (in kiri's screen, to an AI, in the
    hub's pages: `KiriHub.Tasks.operated/2`) are watched; the time from
    `idle_threshold_seconds` (5 minutes) after the last one until the next
    one is idle, written as a segment of its own (`kind` `idle`) when it
    ends. `無操作分` is the part of a row's minutes that was idle, so
    `分 − 無操作分` estimates the time worked. It is empty for time not
    watched (my-task-manager's segments, and those from before): the
    segments recorded while watching say `ops`.
  - The tags are free text for the reports at work (empty when unset).

  The raw CSV (#257, `raw/5`) is the segments as they are, a row each:
  `開始,終了,種類,タスク,ステップ番号,ステップ,待機の内容`, to tell lunch and
  the time after work from the idle segments without settings for them.

  The decisions are pure (`desired/2`, `shift/4`, `csv/5`, `raw/5`); the local time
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

  def close(open, ended),
    do: if(ended > open.start, do: Map.merge(open.seg, %{start: open.start, end: ended, ops: true}))

  @doc """
  The idle time before an operation at `now`: from `threshold` (ms) after
  the last one (`last`) to `now`, or nil when it is not that long.
  """
  def idle(last, now, threshold) do
    if now > last + threshold,
      do: %{kind: "idle", task: nil, step: nil, label: nil, start: last + threshold, end: now}
  end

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
      "end" => State.iso(s.end),
      "ops" => s[:ops] == true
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

  defp of_json(%{"kind" => k, "start" => s, "end" => e} = j) when k in ["step", "wait", "idle"] do
    with a when is_integer(a) <- State.ms(s), b when is_integer(b) <- State.ms(e) do
      %{kind: k, task: j["task"], step: j["step"], label: j["label"], start: a, end: b, ops: j["ops"] == true}
    end
  end

  defp of_json(_), do: nil

  @doc """
  The OS's local time: the local day of a time, the time of a local day's
  midnight, and a time as words (`YYYY-MM-DD HH:MM:SS`).
  """
  def local do
    %{
      day: fn ms ->
        {{y, m, d}, _} = :calendar.universal_time_to_local_time(erl(ms))
        Date.new!(y, m, d)
      end,
      time: fn ms ->
        {{y, m, d}, {h, mi, s}} = :calendar.universal_time_to_local_time(erl(ms))
        NaiveDateTime.to_string(NaiveDateTime.new!(y, m, d, h, mi, s))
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
    {idles, work} = Enum.split_with(segs, &(&1.kind == "idle"))

    rows =
      for seg <- work,
          s = max(seg.start, lo),
          e = min(seg.end, hi),
          e > s,
          {day, a, b} <- split(s, e, tz),
          reduce: %{} do
        acc ->
          idle = if seg[:ops], do: overlap(idles, a, b), else: 0
          add = {b - a, idle, seg[:ops] == true}
          Map.update(acc, {day, seg.task, seg.kind, seg.step, seg.label}, add, &sum(&1, add))
      end
      |> Enum.flat_map(fn {{day, task, kind, step, label}, time} ->
        case tasks[task] do
          nil -> []
          t -> [row(day, t, kind, step, label, time)]
        end
      end)
      |> Enum.sort_by(& &1.order)
      |> Enum.map(&line(&1.cells))

    head = ["日付", "タスク", "ステップ番号", "ステップ", "分", "無操作分", "タグ1", "タグ2"]
    IO.iodata_to_binary(["\uFEFF", line(head) | rows])
  end

  @raw_head ["開始", "終了", "種類", "タスク", "ステップ番号", "ステップ", "待機の内容"]
  @kinds %{"step" => "作業", "wait" => "待機", "idle" => "無操作"}

  @doc """
  The raw CSV (#257): the segments that overlap the local days
  `from`..`to` (both in) as the files have them, a row each in the order
  of their start: not clipped to the days, not split at midnight, the idle
  ones overlapping the work they were in. The time not recorded (resting,
  asleep, the hub down) is a gap between the rows. A task gone is named by
  its id. BOM and CRLF as `csv/5`.
  """
  def raw(segs, state, from, to, tz \\ local()) do
    {lo, hi} = range(from, to, tz)
    tasks = Map.new(state.tasks, &{&1.id, &1})

    rows =
      segs
      |> Enum.filter(&(&1.end > lo and &1.start < hi))
      # At the same start, the work before the idle time in it.
      |> Enum.sort_by(&{&1.start, &1.kind == "idle", &1.end, &1.kind})
      |> Enum.map(fn seg ->
        task = tasks[seg.task]
        i = task && seg.step && Enum.find_index(task.steps, &(&1.id == seg.step))

        line([
          tz.time.(seg.start),
          tz.time.(seg.end),
          @kinds[seg.kind],
          (task && task.title) || seg.task || "",
          if(i, do: "#{i + 1}", else: ""),
          (i && Enum.at(task.steps, i).content) || "",
          seg.label || ""
        ])
      end)

    IO.iodata_to_binary(["\uFEFF", line(@raw_head) | rows])
  end

  defp sum({m1, i1, o1}, {m2, i2, o2}), do: {m1 + m2, i1 + i2, o1 or o2}

  # How much of `a`..`b` the idle segments cover.
  defp overlap(idles, a, b), do: Enum.reduce(idles, 0, &(&2 + max(min(&1.end, b) - max(&1.start, a), 0)))

  # A segment split at local midnights: `[{day, start, end}]`.
  defp split(s, e, tz) do
    day = tz.day.(s)
    next = tz.midnight.(Date.add(day, 1))
    if e <= next, do: [{day, s, e}], else: [{day, s, next} | split(next, e, tz)]
  end

  defp row(day, task, kind, step, label, {ms, idle, watched}) do
    i = Enum.find_index(task.steps, &(&1.id == step))

    {n, words} =
      case kind do
        "step" -> {i && i + 1, i && Enum.at(task.steps, i).content}
        _ -> {nil, if(label in [nil, ""], do: "待機", else: "待機: " <> label)}
      end

    minutes = :erlang.float_to_binary(ms / 60_000, decimals: 2)
    idle = if watched, do: :erlang.float_to_binary(idle / 60_000, decimals: 2), else: ""

    %{
      order: {Date.to_iso8601(day), task.title, task.id, kind == "wait", n || 0, label || ""},
      cells:
        [Date.to_iso8601(day), task.title, if(n, do: "#{n}", else: ""), words || "", minutes, idle] ++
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

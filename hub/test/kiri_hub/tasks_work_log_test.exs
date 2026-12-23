defmodule KiriHub.TasksWorkLogTest do
  # The task manager's work log (#255): which segment counts, when it
  # closes, its files, its CSV (my-task-manager's export), my-task-manager's
  # segments brought in, and /worklog.csv.
  use ExUnit.Case, async: false

  import KiriHub.KiriCase, only: [tmp_dir!: 0]
  import Phoenix.ConnTest
  import Phoenix.LiveViewTest

  alias KiriHub.Tasks
  alias KiriHub.Tasks.{State, WorkLog}

  @endpoint KiriHubWeb.Endpoint
  @t 1_789_000_000_000
  @min 60_000
  @hour 3_600_000

  # Japan's time (no summer time): the CSV's days, wherever the test runs.
  @jst %{
    day: &__MODULE__.jst_day/1,
    midnight: &__MODULE__.jst_midnight/1,
    time: &__MODULE__.jst_time/1
  }
  def jst_day(ms), do: DateTime.to_date(DateTime.from_unix!(ms + 9 * @hour, :millisecond))
  def jst_midnight(d), do: DateTime.to_unix(DateTime.new!(d, ~T[00:00:00]), :millisecond) - 9 * @hour

  def jst_time(ms),
    do:
      DateTime.from_unix!(ms + 9 * @hour, :millisecond)
      |> DateTime.to_naive()
      |> NaiveDateTime.truncate(:second)
      |> to_string()

  defp ms(iso), do: State.ms(iso)

  defp working do
    {:ok, s} = State.create(State.new(), "a", "one\ntwo", true, State.iso(@t))
    {:ok, s} = State.create(s, "b", "x", false, State.iso(@t))
    s
  end

  describe "which segment counts" do
    test "the active step; nothing before a step, nor resting; the wait's on the task waited from" do
      s = working()
      [a, b] = s.tasks
      assert WorkLog.desired(State.new(), nil) == nil
      assert WorkLog.desired(State.rest(s), nil) == nil
      assert WorkLog.desired(s, nil) == %{kind: "step", task: a.id, step: hd(a.steps).id, label: nil}
      wait = %{task: a.id, label: "CI"}
      assert WorkLog.desired(s, wait) == %{kind: "wait", task: a.id, step: nil, label: "CI"}
      {:ok, s2} = State.select(s, hd(b.steps).id, State.iso(@t))
      assert %{kind: "step", task: bid} = WorkLog.desired(s2, wait)
      assert bid == b.id
    end

    test "the same kind stays open; another closes (unless empty) and opens anew; after sleep it closes at the tick before" do
      seg = %{kind: "step", task: "a", step: "1", label: nil}
      other = %{seg | step: "2"}
      open = %{seg: seg, start: @t}
      assert WorkLog.shift(open, seg, @t + @min, @t + @min) == {nil, open}

      assert {%{start: @t, end: e, step: "1"}, %{seg: ^other, start: s}} =
               WorkLog.shift(open, other, @t + @min, @t + 2 * @min)

      assert e == @t + @min and s == @t + 2 * @min
      assert WorkLog.shift(open, nil, @t, @t) == {nil, nil}
      assert WorkLog.shift(nil, seg, @t, @t) == {nil, open}

      assert WorkLog.closing(@t, @t + 20_000) == @t + 20_000
      assert WorkLog.closing(@t, @t + @hour) == @t
    end
  end

  describe "the CSV" do
    test "my-task-manager's export: a BOM, a row a local day and step, split at midnight, the wait apart" do
      s = working()
      [a, b] = s.tasks
      {:ok, s} = State.edit(s, b.id, "b, \"quoted\"", %{}, "", tags: [" P-123 ", "開発, 設計"])
      [one, two] = Enum.map(a.steps, & &1.id)
      # 2026-12-01 23:30 JST = 14:30 UTC.
      t = ms("2026-12-01T14:30:00.000Z")

      segs = [
        # Watched (`ops`), idle from 23:50 to 00:10: 10 minutes on each day.
        %{kind: "step", task: a.id, step: one, label: nil, start: t, end: t + 60 * @min, ops: true},
        %{kind: "idle", task: nil, step: nil, label: nil, start: t + 20 * @min, end: t + 40 * @min},
        %{kind: "step", task: a.id, step: one, label: nil, start: t + 2 * @hour, end: t + 2 * @hour + 90_500},
        %{kind: "step", task: a.id, step: two, label: nil, start: t + 3 * @hour, end: t + 3 * @hour + 10 * @min},
        %{kind: "wait", task: a.id, step: nil, label: "CI", start: t + 4 * @hour, end: t + 4 * @hour + 5 * @min},
        %{kind: "wait", task: a.id, step: nil, label: nil, start: t + 5 * @hour, end: t + 5 * @hour + @min},
        %{kind: "step", task: hd(b.steps) && b.id, step: hd(b.steps).id, label: nil, start: t, end: t + @min},
        %{kind: "step", task: "gone", step: "x", label: nil, start: t, end: t + @min}
      ]

      csv = WorkLog.csv(segs, s, ~D[2026-12-01], ~D[2026-12-02], @jst)
      assert "\uFEFF" <> body = csv

      assert String.split(body, "\r\n", trim: true) == [
               "日付,タスク,ステップ番号,ステップ,分,無操作分,タグ1,タグ2",
               "2026-12-01,a,1,one,30.00,10.00,,",
               "2026-12-01,\"b, \"\"quoted\"\"\",1,x,1.00,,P-123,\"開発, 設計\"",
               "2026-12-02,a,1,one,31.51,10.00,,",
               "2026-12-02,a,2,two,10.00,,,",
               "2026-12-02,a,,待機,1.00,,,",
               "2026-12-02,a,,待機: CI,5.00,,,"
             ]

      # The days given clip the segments: only 12-01.
      assert WorkLog.csv(segs, s, ~D[2026-12-01], ~D[2026-12-01], @jst) =~ "2026-12-01,a,1,one,30.00,10.00,,\r\n"
      refute WorkLog.csv(segs, s, ~D[2026-12-01], ~D[2026-12-01], @jst) =~ "2026-12-02"
      # Nothing: the header all the same.
      assert WorkLog.csv([], s, ~D[2026-11-01], ~D[2026-11-30], @jst) == "\uFEFF日付,タスク,ステップ番号,ステップ,分,無操作分,タグ1,タグ2\r\n"
    end

    test "the raw CSV (#257): the segments as they are, a row each by the start, not clipped nor split" do
      s = working()
      [a, _] = s.tasks
      [one, two] = Enum.map(a.steps, & &1.id)
      # 2026-12-01 23:30 JST = 14:30 UTC.
      t = ms("2026-12-01T14:30:00.000Z")

      segs = [
        %{kind: "step", task: a.id, step: two, label: nil, start: t + 2 * @hour, end: t + 2 * @hour + 90_500},
        %{kind: "idle", task: nil, step: nil, label: nil, start: t + 20 * @min, end: t + 40 * @min},
        %{kind: "step", task: a.id, step: one, label: nil, start: t, end: t + 60 * @min, ops: true},
        %{kind: "wait", task: a.id, step: nil, label: "CI, docs", start: t + 3 * @hour, end: t + 3 * @hour + @min},
        %{kind: "step", task: "gone", step: "x", label: nil, start: t + 4 * @hour, end: t + 4 * @hour + @min},
        # On the day before (11-30): left out.
        %{kind: "step", task: a.id, step: one, label: nil, start: t - 25 * @hour, end: t - 24 * @hour}
      ]

      assert "\uFEFF" <> body = WorkLog.raw(segs, s, ~D[2026-12-01], ~D[2026-12-02], @jst)

      assert String.split(body, "\r\n", trim: true) == [
               "開始,終了,種類,タスク,ステップ番号,ステップ,待機の内容",
               "2026-12-01 23:30:00,2026-12-02 00:30:00,作業,a,1,one,",
               "2026-12-01 23:50:00,2026-12-02 00:10:00,無操作,,,,",
               "2026-12-02 01:30:00,2026-12-02 01:31:30,作業,a,2,two,",
               "2026-12-02 02:30:00,2026-12-02 02:31:00,待機,a,,,\"CI, docs\"",
               "2026-12-02 03:30:00,2026-12-02 03:31:00,作業,gone,,,"
             ]

      # Not clipped: the segment over midnight comes whole with only 12-02.
      assert WorkLog.raw(segs, s, ~D[2026-12-02], ~D[2026-12-02], @jst) =~
               "\r\n2026-12-01 23:30:00,2026-12-02 00:30:00,作業,a,1,one,\r\n"

      assert WorkLog.raw([], s, ~D[2026-11-01], ~D[2026-11-30], @jst) == "\uFEFF開始,終了,種類,タスク,ステップ番号,ステップ,待機の内容\r\n"
    end

    test "the files: a month each by the start; a segment from the month before is read" do
      dir = tmp_dir!()
      nov = ms("2026-11-30T23:00:00.000Z")
      dec = ms("2026-12-05T00:00:00.000Z")
      long = %{kind: "step", task: "a", step: "1", label: nil, start: nov, end: nov + 2 * @hour, ops: true}
      short = %{kind: "wait", task: "a", step: nil, label: "x", start: dec, end: dec + @min, ops: false}
      :ok = WorkLog.append(dir, [long, short])
      assert File.exists?(Path.join(dir, "hub-work-2026-11.jsonl"))
      assert File.exists?(Path.join(dir, "hub-work-2026-12.jsonl"))
      assert WorkLog.read(dir, ms("2026-12-01T00:00:00.000Z"), ms("2027-01-01T00:00:00.000Z")) == [long, short]
      assert WorkLog.read(dir, ms("2026-12-02T00:00:00.000Z"), ms("2027-01-01T00:00:00.000Z")) == [short]
    end
  end

  describe "the process" do
    setup do
      dir = tmp_dir!()
      {:ok, clock} = Agent.start_link(fn -> @t end)
      on_exit(fn -> if Process.alive?(clock), do: Agent.stop(clock) end)
      {:ok, dir: dir, clock: clock}
    end

    defp start(dir, clock, db \\ "none.sqlite3") do
      start_supervised!(
        {Tasks,
         file: Path.join(dir, "tasks.json"),
         db: Path.join(dir, db),
         now: fn -> Agent.get(clock, & &1) end,
         notify: fn _, _ -> :ok end,
         ai: fn -> MapSet.new() end,
         tick: false}
      )
    end

    # Ticks of 10 seconds for `ms`, each handled before the clock moves on.
    defp run(clock, ms) do
      for _ <- 1..div(ms, 10_000) do
        Agent.update(clock, &(&1 + 10_000))
        send(Tasks, :tick)
        Tasks.view()
      end

      Tasks.view()
    end

    defp segments(dir), do: Enum.reject(WorkLog.read(dir, @t - @hour, @t + 24 * @hour), &(&1.kind == "idle"))
    defp idles(dir), do: Enum.filter(WorkLog.read(dir, @t - @hour, @t + 24 * @hour), &(&1.kind == "idle"))

    test "a segment closes when the position moves, at a rest, after sleep, and at the stop", %{dir: dir, clock: clock} do
      start(dir, clock)
      :ok = Tasks.create("a", "one\ntwo", true)
      run(clock, 10 * @min)
      {:ok, :moved} = Tasks.switch("", "")
      run(clock, 5 * @min)
      :ok = Tasks.rest()
      run(clock, 10 * @min)
      :ok = Tasks.wake()
      run(clock, 2 * @min)
      # Asleep for an hour: closed at the tick before, opened again after.
      Agent.update(clock, &(&1 + @hour))
      run(clock, 3 * @min)
      stop_supervised!(Tasks)

      lengths = for s <- segments(dir), do: div(s.end - s.start, 1000)
      assert lengths == [600, 300, 120, 170]
      [a, b, c, d] = segments(dir)
      assert a.step != b.step and b.step == c.step and c.step == d.step
      assert d.start == @t + 27 * @min + @hour + 10_000
      # No operation all along: idle from 5 minutes after the start to the stop.
      assert [%{start: s, end: e}] = idles(dir)
      assert s == @t + 5 * @min and e == @t + 30 * @min + @hour
    end

    test "an operation moves the position to its project's step, ends the idle time", %{dir: dir, clock: clock} do
      start(dir, clock)
      :ok = Tasks.create("k", "one\ntwo", false, project: "/p/kiri")
      :ok = Tasks.create("o", "x", false, project: "/p/other")
      [k, o] = Tasks.view().state.tasks
      # Not started: nothing moves.
      Tasks.operated("sock", "/p/kiri")
      assert Tasks.view().state.here == nil
      :ok = Tasks.select(Enum.at(k.steps, 1).id)
      :ok = Tasks.select(hd(o.steps).id)
      run(clock, @min)
      Tasks.operated("sock", "/p/kiri/src")
      assert Tasks.view().state.here.step == Enum.at(k.steps, 1).id
      # A kiri of no project, or of one with no step remembered: it stays.
      Tasks.operated("sock", "/elsewhere")
      :ok = Tasks.create("n", "y", false, project: "/p/new")
      Tasks.operated("sock", "/p/new")
      assert Tasks.view().state.here.step == Enum.at(k.steps, 1).id
      # Eight minutes with no operation: the last three are idle.
      run(clock, 8 * @min)
      Tasks.operated("sock", "/p/other")
      assert Tasks.view().state.here.step == hd(o.steps).id
      assert [%{start: s, end: e}] = idles(dir)
      assert s == @t + 6 * @min and e == @t + 9 * @min
      # Resting: it stays.
      :ok = Tasks.rest()
      Tasks.operated("sock", "/p/kiri")
      assert Tasks.view().state.here.step == hd(o.steps).id
      # The CSV: the step of k was on from 1 to 9 minutes, idle 3 of them.
      day = WorkLog.local().day.(@t)
      {:ok, csv} = Tasks.csv(day, Date.add(day, 1))
      assert csv =~ ",k,2,two,8.00,3.00,,\r\n"
    end

    test "the wait's time apart, the CSV from the process", %{dir: dir, clock: clock} do
      start(dir, clock)
      :ok = Tasks.create("a", "one", true)
      run(clock, 2 * @min)
      :ok = Tasks.wait("5", "CI")
      run(clock, 3 * @min)
      :ok = Tasks.back("", "")
      run(clock, @min)
      stop_supervised!(Tasks)

      assert [%{kind: "step"}, %{kind: "wait", label: "CI"}, %{kind: "step"}] = segments(dir)

      start(dir, clock)
      day = WorkLog.local().day.(@t)
      {:ok, csv} = Tasks.csv(day, Date.add(day, 1))
      # Idle from 5 minutes (no operation) to the stop at 6.
      assert csv =~ ",a,1,one,3.00,1.00,,\r\n"
      assert csv =~ ",a,,待機: CI,3.00,0.00,,\r\n"
      # The raw: the four segments, the idle one last.
      {:ok, raw} = Tasks.raw(day, Date.add(day, 1))

      assert [_, ",作業,a,1,one,", ",待機,a,,,CI", ",作業,a,1,one,", ",無操作,,,,"] =
               raw |> String.split("\r\n", trim: true) |> Enum.map(&String.replace(&1, ~r/^[^,]*,[^,]*/, ""))
    end

    test "my-task-manager's work log comes in once, after the tasks too", %{dir: dir, clock: clock} do
      if sqlite = System.find_executable("sqlite3") do
        db = Path.join(dir, "state.sqlite3")

        sql = """
        CREATE TABLE work_segment (id TEXT PRIMARY KEY NOT NULL, kind TEXT NOT NULL, task_id TEXT NOT NULL,
          step_id TEXT, label TEXT, started_at TEXT NOT NULL, ended_at TEXT NOT NULL) STRICT;
        INSERT INTO work_segment VALUES
          ('w1', 'step', 't1', 's1', NULL, '2026-11-11T01:00:00.000Z', '2026-11-11T01:30:00.000Z'),
          ('w2', 'wait', 't1', NULL, 'AI', '2026-12-01T01:00:00.000Z', '2026-12-01T01:05:00.000Z');
        """

        {_, 0} = System.cmd(sqlite, [db, sql])
        start(dir, clock, "state.sqlite3")
        assert Tasks.view().work_importable
        assert {:ok, 2} = Tasks.import_work()
        refute Tasks.view().work_importable
        assert {:error, _} = Tasks.import_work()

        assert [%{kind: "step", step: "s1"}] =
                 WorkLog.read(dir, ms("2026-11-11T00:00:00.000Z"), ms("2026-11-12T00:00:00.000Z"))

        assert [%{kind: "wait", label: "AI"}] =
                 WorkLog.read(dir, ms("2026-12-01T00:00:00.000Z"), ms("2026-12-02T00:00:00.000Z"))
      end
    end
  end

  describe "the panel's work log" do
    test "the days change the download's link; the import of the work log shows while it has not come in" do
      dir = tmp_dir!()
      start_supervised!({KiriHub.Kiri.Watcher, cwd: dir, state_dir: Path.join(dir, "state"), every: 100, all: true})
      File.write!(Path.join(dir, "state.sqlite3"), "")
      start_supervised!({Tasks, file: Path.join(dir, "tasks.json"), db: Path.join(dir, "state.sqlite3"), tick: false})
      t = KiriHub.token()

      {:ok, view, _} =
        build_conn() |> Map.put(:host, "127.0.0.1") |> put_connect_params(%{"t" => t}) |> live("/all?t=#{t}")

      view |> element("#tasks button", "tasks") |> render_click()
      assert has_element?(view, "#timportwork")
      view |> form("#tworklog", %{from: "2026-11-01", to: "2026-11-30"}) |> render_change()
      href = "/worklog.csv?" <> URI.encode_query(%{"t" => t, "from" => "2026-11-01", "to" => "2026-11-30"})
      assert has_element?(view, ~s(#tcsv[href="#{href}"]))
      raw = "/worklog.csv?" <> URI.encode_query(%{"t" => t, "from" => "2026-11-01", "to" => "2026-11-30", "raw" => "1"})
      assert has_element?(view, ~s(#traw[href="#{raw}"]))
    end
  end

  describe "/worklog.csv" do
    setup do
      dir = tmp_dir!()
      start_supervised!({Tasks, file: Path.join(dir, "tasks.json"), db: Path.join(dir, "none.sqlite3"), tick: false})
      :ok
    end

    defp get_csv(t, query) do
      build_conn() |> Map.put(:host, "127.0.0.1") |> get("/worklog.csv?" <> URI.encode_query(Map.put(query, "t", t)))
    end

    test "a download for the person at this machine; days checked" do
      conn = get_csv(KiriHub.token(), %{"from" => "2026-12-01", "to" => "2026-12-31"})
      assert conn.status == 200
      disposition = ~s(attachment; filename="work-log-2026-12-01-2026-12-31.csv")
      assert Plug.Conn.get_resp_header(conn, "content-disposition") == [disposition]
      assert "\uFEFF日付," <> _ = conn.resp_body

      conn = get_csv(KiriHub.token(), %{"from" => "2026-12-01", "to" => "2026-12-31", "raw" => "1"})
      assert conn.status == 200
      disposition = ~s(attachment; filename="work-log-raw-2026-12-01-2026-12-31.csv")
      assert Plug.Conn.get_resp_header(conn, "content-disposition") == [disposition]
      assert "\uFEFF開始," <> _ = conn.resp_body

      assert get_csv(KiriHub.token(), %{}).status == 200
      assert get_csv(KiriHub.token(), %{"from" => "2026-12-32"}).status == 400
      assert get_csv(KiriHub.token(), %{"from" => "2026-12-02", "to" => "2026-12-01"}).status == 400

      {:ok, guest} = KiriHub.Invites.create("guest", false)
      on_exit(fn -> KiriHub.Invites.revoke("guest") end)
      assert get_csv(guest, %{}).status == 403
    end
  end
end

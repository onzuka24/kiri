defmodule KiriHub.TasksTest do
  # The task manager (#252): its decisions (State), its file, my-task-manager's
  # database brought in, and its panel on /all.
  use ExUnit.Case, async: false

  import KiriHub.KiriCase, only: [tmp_dir!: 0, wait_until: 2]
  import Phoenix.ConnTest
  import Phoenix.LiveViewTest

  alias KiriHub.Kiri.Watcher
  alias KiriHub.Tasks
  alias KiriHub.Tasks.State

  @endpoint KiriHubWeb.Endpoint
  @t0 "2026-12-23T00:00:00.000Z"
  @t1 "2026-12-23T01:00:00.000Z"

  defp task(title, text, start \\ false, s \\ State.new()) do
    {:ok, s} = State.create(s, title, text, start, @t0)
    s
  end

  defp contents(s), do: for(t <- s.tasks, st <- t.steps, do: st.content)

  describe "State" do
    test "a task needs a title and a step; blank lines are not steps" do
      assert {:error, _} = State.create(State.new(), " ", "a", false, @t0)
      assert {:error, _} = State.create(State.new(), "t", " \n\n", false, @t0)
      s = task("t", "one\n\n  two \n")
      assert contents(s) == ["one", "two"]
      assert s.here == nil
      assert State.current(s) == nil
    end

    test "created and started: on its first step, active from then" do
      s = task("t", "one\ntwo", true)
      assert %{n: 1, m: 2, step: %{content: "one"}} = State.current(s)
      assert %{active: true, since: @t0} = s.here
    end

    test "switching notes the step left and goes to the next; from the last it stays" do
      s = task("t", "one\ntwo", true)
      {:ok, s, :moved} = State.switch(s, "stopped at x", "", @t1)
      assert %{n: 2, step: %{content: "two"}} = State.current(s)
      assert hd(hd(s.tasks).steps).note == "stopped at x"
      # Moving while active keeps when it became active.
      assert s.here.since == @t0
      # Switching never completes.
      assert Enum.all?(hd(s.tasks).steps, &(&1.done == nil))

      {:ok, s2, :last} = State.switch(s, "", "", @t1)
      assert State.current(s2).n == 2
    end

    test "the note field: left as shown, emptied, written" do
      assert State.note_edit("memo", "memo") == :keep
      assert State.note_edit(" memo\n", "memo") == :keep
      assert State.note_edit("", "memo") == :clear
      assert State.note_edit("", "") == :keep
      assert State.note_edit("new", "memo") == {:write, "new"}

      s = task("t", "one", true)
      {:ok, s, :last} = State.switch(s, "memo", "", @t1)
      assert State.current(s).step.note == "memo"
      {:ok, s, :last} = State.switch(s, "memo", "memo", @t1)
      assert State.current(s).step.note == "memo"
      {:ok, s, :last} = State.switch(s, "", "memo", @t1)
      assert State.current(s).step.note == nil
    end

    test "completing marks the step done and stays; done tasks leave the list once left" do
      s = task("a", "one", true)
      s = task("b", "two", false, s)
      {:ok, s} = State.complete(s, "", "", @t1)
      assert %{n: 1, step: %{done: @t1}} = State.current(s)
      # Done again: the first time stays.
      {:ok, s} = State.complete(s, "", "", "2026-12-24T00:00:00.000Z")
      assert State.current(s).step.done == @t1
      # The current position holds it in the list.
      assert Enum.map(State.visible(s), & &1.title) == ["a", "b"]
      [_, b] = s.tasks
      {:ok, s} = State.select(s, hd(b.steps).id, @t1)
      assert Enum.map(State.visible(s), & &1.title) == ["b"]
    end

    test "selecting from the list makes an inactive position active from now" do
      s = task("a", "one\ntwo", true)
      s = %{s | here: %{s.here | active: false}}
      [a] = s.tasks
      {:ok, s} = State.select(s, Enum.at(a.steps, 1).id, @t1)
      assert %{active: true, since: @t1} = s.here
      assert {:error, _} = State.select(s, "nope", @t1)
    end

    test "editing changes words only: no step emptied, steps added at the end" do
      s = task("a", "one\ntwo", true)
      {:ok, s, :moved} = State.switch(s, "memo", "", @t1)
      [a] = s.tasks
      [one, two] = a.steps
      assert {:error, _} = State.edit(s, a.id, "a", %{one.id => " "}, "")
      assert {:error, _} = State.edit(s, a.id, "", %{}, "")
      {:ok, s} = State.edit(s, a.id, "A", %{one.id => "ONE"}, "three\n\nfour")
      assert hd(s.tasks).title == "A"
      assert contents(s) == ["ONE", "two", "three", "four"]
      assert hd(hd(s.tasks).steps).note == "memo"
      assert s.here.step == two.id
    end

    test "the file's JSON gives the state back" do
      s = task("a", "one\ntwo", true)
      {:ok, s, :moved} = State.switch(s, "memo", "", @t1)
      s = %{s | ideas: [%{id: "i", content: "idea", created: @t0}]}
      assert {:ok, ^s} = s |> State.to_json() |> Jason.encode!() |> Jason.decode!() |> State.from_json()
      assert State.from_json(%{"tasks" => [%{"id" => "x", "title" => "t", "steps" => []}]}) == :error
      assert State.from_json(%{"nope" => 1}) == :error
    end
  end

  describe "the process" do
    test "a change is saved and told; the file gives it back" do
      dir = tmp_dir!()
      file = Path.join(dir, "tasks.json")
      start_supervised!({Tasks, file: file, db: Path.join(dir, "none.sqlite3")})
      Phoenix.PubSub.subscribe(KiriHub.PubSub, Tasks.topic())

      assert {:error, _} = Tasks.switch("", "")
      assert :ok = Tasks.create("t", "one\ntwo", true)
      assert_receive {:tasks, %{state: %{here: %{}}, importable: false, broken: nil}}
      assert {:ok, :moved} = Tasks.switch("memo", "")
      stop_supervised!(Tasks)

      start_supervised!({Tasks, file: file})
      assert %{n: 2, task: %{title: "t"}} = State.current(Tasks.view().state)
    end

    test "a file that cannot be read is set aside, never written over" do
      dir = tmp_dir!()
      file = Path.join(dir, "tasks.json")
      File.write!(file, "{not json")
      start_supervised!({Tasks, file: file, db: Path.join(dir, "none.sqlite3")})
      %{broken: aside, state: %{tasks: []}} = Tasks.view()
      assert File.read!(aside) == "{not json"
      refute File.exists?(file)
    end

    test "my-task-manager's database comes in, only while there is no task" do
      sqlite = System.find_executable("sqlite3")

      if sqlite do
        dir = tmp_dir!()
        db = Path.join(dir, "state.sqlite3")

        sql = """
        CREATE TABLE task (id TEXT PRIMARY KEY NOT NULL, title TEXT NOT NULL) STRICT;
        CREATE TABLE step (id TEXT PRIMARY KEY NOT NULL, task_id TEXT NOT NULL, ordinal INTEGER NOT NULL,
          content TEXT NOT NULL, completed_at TEXT, interruption_note TEXT) STRICT;
        CREATE TABLE current_position (id INTEGER PRIMARY KEY NOT NULL, task_id TEXT NOT NULL, step_id TEXT NOT NULL,
          is_active INTEGER NOT NULL, activated_at TEXT NOT NULL) STRICT;
        CREATE TABLE idea (id TEXT PRIMARY KEY NOT NULL, content TEXT NOT NULL, created_at TEXT NOT NULL) STRICT;
        INSERT INTO task VALUES ('t1', '題名'), ('t2', 'もう一つ');
        INSERT INTO step VALUES ('s2', 't1', 2, '二つ目', NULL, NULL), ('s1', 't1', 1, '一つ目', '#{@t0}', 'メモ'),
          ('s3', 't2', 1, 'x', NULL, NULL);
        INSERT INTO current_position VALUES (1, 't1', 's2', 0, '#{@t1}');
        INSERT INTO idea VALUES ('i1', '思いつき', '#{@t0}');
        """

        {_, 0} = System.cmd(sqlite, [db, sql])
        start_supervised!({Tasks, file: Path.join(dir, "tasks.json"), db: db})
        assert Tasks.view().importable
        assert {:ok, 2} = Tasks.import()

        %{state: s, importable: false} = Tasks.view()
        assert contents(s) == ["一つ目", "二つ目", "x"]
        assert hd(hd(s.tasks).steps) == %{id: "s1", content: "一つ目", done: @t0, note: "メモ"}
        assert s.here == %{task: "t1", step: "s2", active: false, since: @t1}
        assert s.ideas == [%{id: "i1", content: "思いつき", created: @t0}]
        assert {:error, _} = Tasks.import()
      end
    end
  end

  describe "the panel on /all" do
    setup do
      dir = tmp_dir!()
      start_supervised!({Watcher, cwd: dir, state_dir: Path.join(dir, "state/kiri"), every: 100, all: true})
      start_supervised!({Tasks, file: Path.join(dir, "tasks.json"), db: Path.join(dir, "none.sqlite3")})
      :ok
    end

    defp open(t) do
      {:ok, view, _} =
        build_conn() |> Map.put(:host, "127.0.0.1") |> put_connect_params(%{"t" => t}) |> live("/all?t=#{t}")

      view
    end

    test "create, switch with a note, complete, choose in the list, edit" do
      view = open(KiriHub.token())
      assert render(view) =~ "No current step"

      view |> element("#tasks button", "new task") |> render_click()
      view |> form("#tcreate", %{title: "書く", steps: "下書き\n見直す"}) |> render_submit(%{"do" => "start"})
      assert has_element?(view, "#tnote .tstep", "下書き")
      assert has_element?(view, "#tnote .tpos", "step 1 of 2")

      # Another page shows the change too.
      other = open(KiriHub.token())
      assert has_element?(other, "#tnote .tstep", "下書き")

      view |> form("#tnote", %{note: "二段落目から"}) |> render_submit(%{"do" => "switch"})
      assert has_element?(view, "#tnote .tstep", "見直す")
      wait_until(fn -> has_element?(other, "#tnote .tstep", "見直す") end, 2_000)

      view |> form("#tnote", %{}) |> render_submit(%{"do" => "done"})
      assert has_element?(view, "#tlist")
      assert has_element?(view, "#tlist .trow.here", "見直す")
      assert render(view) =~ "✓"

      view |> element("#tlist .trow", "下書き") |> render_click()
      assert has_element?(view, "#tnote .tstep", "下書き")
      assert has_element?(view, "#tnote textarea", "二段落目から")

      view |> element("#tnote button", "edit task") |> render_click()
      [task] = Tasks.view().state.tasks
      [one, _] = task.steps
      view |> form("#tedit", %{title: "書く", step: %{one.id => ""}, more: ""}) |> render_submit()
      assert render(view) =~ "a step cannot be emptied"
      view |> form("#tedit", %{title: "書く", step: %{one.id => "下書きする"}, more: "出す"}) |> render_submit()
      assert has_element?(view, "#tnote .tstep", "下書きする")
      assert has_element?(view, "#tnote .tpos", "step 1 of 3")
    end

    test "only the person at this machine has it" do
      {:ok, guest} = KiriHub.Invites.create("guest", false)
      on_exit(fn -> KiriHub.Invites.revoke("guest") end)
      refute has_element?(open(guest), "#tasks")
    end
  end
end

defmodule KiriHub.TasksProjectTest do
  # Tasks and projects (#256): a task's project, the step each project was
  # last on, and the line its kiri's status cells show.
  use ExUnit.Case, async: true

  alias KiriHub.Tasks.State

  @t "2026-12-23T03:00:00.000Z"

  defp make(s, title, text, start, project) do
    {:ok, s} = State.create(s, title, text, start, @t, project: project)
    {State.remember(s), List.last(s.tasks)}
  end

  test "a task's project: chosen when made, changed, kept or taken away when edited, kept in the file" do
    {s, a} = make(State.new(), "a", "one", false, "/p/kiri/")
    assert a.project == "/p/kiri"
    {s, b} = make(s, "b", "x", false, " ")
    assert b.project == nil
    {:ok, s} = State.edit(s, a.id, "a", %{}, "")
    assert hd(s.tasks).project == "/p/kiri"
    {:ok, s} = State.edit(s, a.id, "a", %{}, "", project: "/p/other")
    assert hd(s.tasks).project == "/p/other"
    {:ok, s} = State.edit(s, a.id, "a", %{}, "", project: "")
    assert hd(s.tasks).project == nil
    {:ok, s} = State.edit(s, a.id, "a", %{}, "", project: "/p/kiri")
    {:ok, s} = State.select(s, hd(a.steps).id, @t)
    s = State.remember(s)
    assert s.places == %{"/p/kiri" => hd(a.steps).id}
    assert {:ok, ^s} = s |> State.to_json() |> Jason.encode!() |> Jason.decode!() |> State.from_json()
    # A file from before #256.
    steps = [%{"id" => "s", "content" => "c"}]
    {:ok, old} = State.from_json(%{"tasks" => [%{"id" => "t", "title" => "t", "steps" => steps}]})
    assert hd(old.tasks).project == nil and old.places == %{} and hd(old.tasks).tags == ["", ""]
  end

  test "a task's two tags: one line each, kept when an edit gives none, offered again, kept in the file" do
    {:ok, s} = State.create(State.new(), "a", "one", false, @t, tags: [" P-123\n", "開発"])
    assert hd(s.tasks).tags == ["P-123", "開発"]
    {:ok, s} = State.create(s, "b", "x", false, @t)
    assert List.last(s.tasks).tags == ["", ""]
    assert {:error, _} = State.create(s, "c", "x", false, @t, tags: [String.duplicate("x", 101), ""])
    [a, b] = s.tasks
    {:ok, s} = State.edit(s, a.id, "A", %{}, "")
    assert hd(s.tasks).tags == ["P-123", "開発"]
    {:ok, s} = State.edit(s, b.id, "b", %{}, "", tags: ["P-123", "保守"])
    assert State.tags_used(s) == [["P-123"], ["保守", "開発"]]
    assert {:error, _} = State.edit(s, b.id, "b", %{}, "", tags: ["", String.duplicate("x", 101)])
    {:ok, s} = State.edit(s, b.id, "b", %{}, "", tags: ["", ""])
    assert List.last(s.tasks).tags == ["", ""]
    assert {:ok, ^s} = s |> State.to_json() |> Jason.encode!() |> Jason.decode!() |> State.from_json()
  end

  test "the project of a kiri: the deepest one that is its directory or holds it" do
    {s, _} = make(State.new(), "a", "one", false, "/p/kiri")
    {s, _} = make(s, "b", "x", false, "/p/kiri/hub")
    assert State.project_of(s, "/p/kiri") == "/p/kiri"
    assert State.project_of(s, "/p/kiri/src") == "/p/kiri"
    assert State.project_of(s, "/p/kiri/hub/lib") == "/p/kiri/hub"
    assert State.project_of(s, "/p/kiri-other") == nil
    assert State.project_of(s, nil) == nil
  end

  test "where a project is: the current step in it, else the step it was last on; the line" do
    {s, a} = make(State.new(), "エディタ見直し", "Qiita記事作成\n見直す", true, "/p/kiri")
    assert State.line_for(s, "/p/kiri") == "エディタ見直し ▸ Qiita記事作成"
    {:ok, s, :moved} = State.switch(s, "", "", @t)
    s = State.remember(s)
    assert State.line_for(s, "/p/kiri/src") == "エディタ見直し ▸ 見直す"
    # Elsewhere now: the project keeps its last step; the other has none yet.
    {s, _} = make(s, "私用", "買い物", true, nil)
    assert State.current(s).task.title == "私用"
    assert State.line_for(s, "/p/kiri") == "エディタ見直し ▸ 見直す"
    {s, b} = make(s, "別", "x", false, "/p/other")
    assert State.line_for(s, "/p/other") == nil
    {:ok, s} = State.select(s, hd(b.steps).id, @t)
    s = State.remember(s)
    assert State.line_for(s, "/p/other") == "別 ▸ x"
    assert State.line_for(s, "/p/kiri") == "エディタ見直し ▸ 見直す"
    # The task taken out of the project: its old place shows nothing.
    {:ok, s} = State.edit(s, a.id, a.title, %{}, "", project: "/p/elsewhere")
    assert State.line_for(s, "/p/kiri") == nil
    assert State.line_for(s, "/nowhere") == nil
    # At most 200 characters (kiri's limit).
    {s, _} = make(s, String.duplicate("長", 150), String.duplicate("い", 100), true, "/p/long")
    assert String.length(State.line_for(s, "/p/long")) == 200
  end
end

defmodule KiriHub.SessionOperatedTest do
  # The person's operations seen in kiri's states (#255).
  use ExUnit.Case, async: true

  alias KiriHub.Kiri.Session

  @st %{
    "mode" => "normal",
    "buffer" => 0,
    "window" => 1,
    "tab" => 1,
    "pending" => "",
    "cwd" => "/p",
    "version" => 3,
    "cursor" => %{"line" => 0, "col" => 0},
    "windows" => [%{"id" => 1, "cursor" => %{"line" => 0, "col" => 0}, "top" => 0}],
    "message" => nil
  }

  test "kiri's screen changing is an operation; an AI's edit moving the cursor is not" do
    working = [%{"state" => "working"}]
    refute Session.operated?(nil, @st, [])
    refute Session.operated?(@st, @st, [])
    refute Session.operated?(@st, %{@st | "message" => %{"text" => "x"}}, [])

    for {k, v} <- [{"mode", "insert"}, {"buffer", 1}, {"window", 2}, {"tab", 2}, {"pending", "d"}, {"cwd", "/q"}] do
      assert Session.operated?(@st, %{@st | k => v}, working), k
    end

    moved = %{@st | "cursor" => %{"line" => 3, "col" => 0}}
    scrolled = %{@st | "windows" => [%{"id" => 1, "cursor" => %{"line" => 0, "col" => 0}, "top" => 5}]}
    assert Session.operated?(@st, moved, working)
    assert Session.operated?(@st, scrolled, [])
    assert Session.operated?(@st, %{moved | "version" => 4}, [])
    refute Session.operated?(@st, %{moved | "version" => 4}, working)
  end
end

defmodule KiriHub.TasksProjectKiriTest do
  # The hub's note in a real kiri (#256): the task of kiri's project, in the
  # status cells (`agents`), following the task manager.
  use KiriHub.KiriCase, async: false

  import Phoenix.ConnTest
  import Phoenix.LiveViewTest

  alias KiriHub.Kiri.Session
  alias KiriHub.Tasks

  @endpoint KiriHubWeb.Endpoint

  defp note(pid) do
    Enum.find_value(Session.snapshot(pid).agents, fn a -> a["name"] == "kiri hub" && {:ok, a["note"]} end)
  end

  test "the hub's note is the task of kiri's project, and follows it" do
    dir = tmp_dir!()
    kiri = start_kiri(dir)
    start_supervised!({Tasks, file: Path.join(dir, "tasks.json"), db: Path.join(dir, "none.sqlite3"), tick: false})
    pid = start_supervised!({Session, socket: kiri.socket})
    cwd = Session.snapshot(pid).state["cwd"]
    assert note(pid) == {:ok, nil}

    :ok = Tasks.create("書く", "下書き\n見直す", true, project: cwd)
    wait_until(fn -> note(pid) == {:ok, "書く ▸ 下書き"} end, 5_000)
    {:ok, :moved} = Tasks.switch("", "")
    wait_until(fn -> note(pid) == {:ok, "書く ▸ 見直す"} end, 5_000)

    # Another task, of no project: kiri's project keeps its last step.
    :ok = Tasks.create("私用", "買い物", true)
    Process.sleep(200)
    assert note(pid) == {:ok, "書く ▸ 見直す"}

    # Out of the project: no note.
    [t | _] = Tasks.view().state.tasks
    :ok = Tasks.edit(t.id, t.title, %{}, "", project: "")
    wait_until(fn -> note(pid) == {:ok, nil} end, 5_000)

    # A session that comes later asks for the view.
    :ok = Tasks.edit(t.id, t.title, %{}, "", project: cwd)
    stop_supervised!(Session)
    pid = start_supervised!({Session, socket: kiri.socket})
    wait_until(fn -> note(pid) == {:ok, "書く ▸ 見直す"} end, 5_000)

    # Away on a task of no project, the person types in this kiri: the
    # position comes back to its project's step (#255).
    :ok = Tasks.create("私用2", "x", true)
    assert KiriHub.Tasks.State.current(Tasks.view().state).task.title == "私用2"
    {:ok, _} = Session.call(pid, "keys", %{keys: "ox\e"})
    wait_until(fn -> KiriHub.Tasks.State.current(Tasks.view().state).step.content == "見直す" end, 5_000)
  end

  test "hub.sock's here: the kiri of the current step's project, for kiri-hub pair (#251)" do
    alias KiriHub.Kiri.Watcher
    alias KiriHub.Test.Raw

    dir = tmp_dir!()
    kiri = start_kiri(dir)
    start_supervised!({Tasks, file: Path.join(dir, "tasks.json"), db: Path.join(dir, "none.sqlite3"), tick: false})
    start_supervised!({Watcher, name: :watcher_here, cwd: dir, state_dir: Path.join(dir, "state/kiri"), every: 100})
    path = Path.join(dir, "hub.sock")
    start_supervised!({KiriHub.ToolSocket, name: :tools_here, path: path, watcher: :watcher_here})
    wait_until(fn -> Watcher.current(:watcher_here) != nil end, 3_000)
    [%{cwd: cwd}] = Watcher.sessions(:watcher_here)
    t = Raw.start!(path)

    assert {:error, %{"code" => 404, "message" => "no step is current" <> _}} = Raw.call(t, "here")
    :ok = Tasks.create("私用", "x", true)
    assert {:error, %{"code" => 404, "message" => "the task 私用 has no project"}} = Raw.call(t, "here")
    :ok = Tasks.create("よそ", "x", true, project: Path.join(dir, "elsewhere"))
    assert {:error, %{"code" => 404, "message" => "no kiri works in " <> _}} = Raw.call(t, "here")
    :ok = Tasks.create("書く", "x", true, project: cwd)
    assert {:ok, %{"socket" => sock, "project" => ^cwd}} = Raw.call(t, "here")
    assert KiriHub.Kiri.Finder.real(sock) == KiriHub.Kiri.Finder.real(kiri.socket)
  end

  test "the panel's task links to the desk of its project's kiri (#251)" do
    alias KiriHub.Kiri.Watcher

    dir = tmp_dir!()
    _kiri = start_kiri(dir)
    start_supervised!({Watcher, cwd: dir, state_dir: Path.join(dir, "state/kiri"), every: 100, all: true})
    start_supervised!({Tasks, file: Path.join(dir, "tasks.json"), db: Path.join(dir, "none.sqlite3"), tick: false})
    wait_until(fn -> Watcher.sessions() != [] end, 3_000)
    [%{cwd: cwd, key: key}] = Watcher.sessions()
    :ok = Tasks.create("書く", "x", true, project: Path.join(cwd, "sub"))
    t = KiriHub.token()

    {:ok, view, _} =
      build_conn() |> Map.put(:host, "127.0.0.1") |> put_connect_params(%{"t" => t}) |> live("/all?t=#{t}")

    view |> element("#tnote button", "tasks") |> render_click()
    view |> element("#tlist .ttitle", "書く") |> render_click()
    # The kiri works above the project: not that project's (`project_of`).
    assert has_element?(view, "#tlist button.tdesk", "open")
    [task] = Tasks.view().state.tasks
    :ok = Tasks.edit(task.id, task.title, %{}, "", project: cwd)
    wait_until(fn -> has_element?(view, "#tlist a.tdesk", "desk") end, 2_000)
    assert has_element?(view, ~s(#tlist a.tdesk[href="#{KiriHubWeb.Pick.url("/desk", t, key)}"]))
  end
end

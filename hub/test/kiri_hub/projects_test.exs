defmodule KiriHub.ProjectsTest do
  # The projects of the hub of every kiri (#195): a directory's kiri found
  # or started on a pty (kiri-hub's, see term_test.exs), its desk, closing
  # it, and the hub's `quit`, which keep every unsaved edit.
  use KiriHub.KiriCase, async: false

  alias KiriHub.{Desk, Projects, Term}
  alias KiriHub.Kiri.Watcher
  alias KiriHub.Test.Raw

  setup do
    unless File.exists?(Term.program()) do
      if System.get_env("CI"), do: flunk("no kiri-hub at #{Term.program()}: cargo build --release")
    end

    dir = tmp_dir!()
    proj = Path.join(dir, "proj")
    # (Where start_kiri's kiri leaves its session's file too.)
    state = Path.join(proj, "state")
    File.mkdir_p!(proj)
    File.write!(Path.join(proj, "a.txt"), "alpha\n")
    shown = Path.join(dir, "shown")
    File.write!(shown, "#!/bin/sh\nexec cat\n")
    File.chmod!(shown, 0o755)
    Application.put_env(:kiri_hub, :desk, shell: shown, agents: "claude")
    on_exit(fn -> Application.delete_env(:kiri_hub, :desk) end)

    start_supervised!({Watcher, all: true, cwd: dir, state_dir: Path.join(state, "kiri"), every: 100})

    start_supervised!(
      {Projects, file: Path.join(dir, "projects.json"), args: ["--clean"], env: [{"XDG_STATE_HOME", state}]}
    )

    {:ok, dir: dir, proj: proj, pty: File.exists?(Term.program())}
  end

  test "a kiri started for a directory: its terminal, its desk with kiri in the dock, closed when saved", c do
    if c.pty do
      assert {:error, _} = Projects.open(Path.join(c.dir, "nowhere"))
      assert {:ok, sock, true} = Projects.open(c.proj)
      assert Projects.owned?(sock)
      assert Projects.recent() == [KiriHub.Kiri.Finder.real(c.proj)]
      assert File.read!(Path.join(c.dir, "projects.json")) =~ "proj"
      # Its screen is a terminal of the hub's.
      wait_until(fn -> match?({:ok, out, _, true} when out != "", Term.attach(sock, "kiri")) end, 5_000)

      # Again: the same kiri, not another.
      assert {:ok, ^sock, false} = Projects.open(c.proj)

      # Its desk: the grid's seven, and kiri itself in the dock (not closed there).
      panels = Desk.join(sock)
      assert Enum.map(panels, & &1.kind) == ~w(agent agent agent agent editor status lookout kiri)
      assert %{id: "kiri", cell: "K", min: true} = List.last(panels)
      assert {:error, _} = Desk.close(sock, "kiri")

      # Unsaved: neither closed nor the hub stopped.
      editor = Raw.start!(sock)
      {:ok, _} = Raw.call(editor, "hello", %{name: "ed"})
      {:ok, _} = Raw.call(editor, "open", %{path: "a.txt"})
      {:ok, _} = Raw.call(editor, "set_lines", %{path: "a.txt", start: 0, end: 1, lines: ["beta"]})
      assert [%{socket: ^sock, files: ["a.txt"]}] = Projects.unsaved()
      assert {:error, m} = Projects.close(sock)
      assert m =~ "unsaved: a.txt"

      {:ok, _} = Raw.call(editor, "save", %{path: "a.txt"})
      assert Projects.unsaved() == []
      assert Projects.close(sock) == :ok
      wait_until(fn -> not Projects.owned?(sock) end, 5_000)
      assert File.read!(Path.join(c.proj, "a.txt")) == "beta\n"
    end
  end

  test "the tools' socket: a project's desk, a kiri's desk, and quit that keeps unsaved edits", c do
    if c.pty do
      path = Path.join(c.dir, "t.sock")
      start_supervised!({KiriHub.ToolSocket, name: :projects_tools, path: path})
      t = Raw.start!(path)
      me = self()
      Application.put_env(:kiri_hub, :stop, fn -> send(me, :stopped) end)
      on_exit(fn -> Application.delete_env(:kiri_hub, :stop) end)

      assert {:ok, %{"url" => url, "socket" => sock, "started" => true}} = Raw.call(t, "project", %{dir: c.proj})
      assert url == KiriHub.page_url("/desk", sock) and url =~ "/desk?t=" and url =~ "&s=#{Watcher.key(sock)}"
      assert {:ok, %{"url" => ^url}} = Raw.call(t, "desk", %{socket: sock})
      assert {:error, %{"code" => 404}} = Raw.call(t, "desk", %{socket: "/no/kiri.sock"})
      assert {:ok, %{"url" => all}} = Raw.call(t, "url", %{page: "/all"})
      assert all == KiriHub.page_url("/all")

      editor = Raw.start!(sock)
      {:ok, _} = Raw.call(editor, "open", %{path: "a.txt"})
      {:ok, _} = Raw.call(editor, "set_lines", %{path: "a.txt", start: 0, end: 1, lines: ["gamma"]})
      assert {:error, %{"code" => 409, "message" => m, "data" => %{"unsaved" => [file]}}} = Raw.call(t, "quit")
      assert m =~ "unsaved" and file == Path.join(KiriHub.Kiri.Finder.real(c.proj), "a.txt")
      refute_receive :stopped, 400
      assert {:ok, %{}} = Raw.call(t, "quit", %{force: true})
      assert_receive :stopped, 1_000
    end
  end

  test "a directory whose kiri works already: that one, not started here, with a light desk", c do
    if c.pty do
      kiri = start_kiri(c.proj)
      # (The session's file names the socket by its real path: /private/var/….)
      real = KiriHub.Kiri.Finder.real(kiri.socket)
      wait_until(fn -> Enum.any?(Watcher.sessions(), &(KiriHub.Kiri.Finder.real(&1.socket) == real)) end, 5_000)
      assert {:ok, sock, false} = Projects.open(c.proj)
      assert KiriHub.Kiri.Finder.real(sock) == real
      refute Projects.owned?(sock)
      assert {:error, _} = Projects.close(sock)
      assert Enum.map(Desk.join(sock), & &1.kind) == ~w(editor status)
    end
  end
end

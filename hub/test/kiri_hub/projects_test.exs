defmodule KiriHub.ProjectsTest do
  # The projects of the hub of every kiri (#195): a directory's kiri found
  # or started on a pty (kiri-hub's, see term_test.exs), its desk, closing
  # it, and the hub's `quit`, which keep every unsaved edit.
  use KiriHub.KiriCase, async: false

  import Phoenix.ConnTest
  import Phoenix.LiveViewTest

  @endpoint KiriHubWeb.Endpoint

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
      {Projects, file: Path.join(dir, "projects.json"), args: ["--clean"], env: [{"XDG_STATE_HOME", state}], dir: dir}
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

  test "/all stops the hub: not while a kiri it started is unsaved, unless told to", c do
    if c.pty do
      me = self()
      Application.put_env(:kiri_hub, :stop, fn -> send(me, :stopped) end)
      on_exit(fn -> Application.delete_env(:kiri_hub, :stop) end)
      assert {:ok, sock, true} = Projects.open(c.proj)
      editor = Raw.start!(sock)
      {:ok, _} = Raw.call(editor, "open", %{path: "a.txt"})
      {:ok, _} = Raw.call(editor, "set_lines", %{path: "a.txt", start: 0, end: 1, lines: ["delta"]})

      page = fn key ->
        {:ok, view, _} =
          build_conn()
          |> Map.put(:host, "127.0.0.1")
          |> put_connect_params(%{"t" => key})
          |> live("/all?t=" <> key)

        view
      end

      # Only the person at this machine has the button.
      {:ok, guest} = KiriHub.Invites.create("stopguest", true)
      on_exit(fn -> KiriHub.Invites.revoke("stopguest") end)
      refute has_element?(page.(guest), "#stop-hub")

      view = page.(KiriHub.token())
      view |> element("#stop-hub") |> render_click()
      assert has_element?(view, "#unsaved", "a.txt")
      refute_receive :stopped, 400
      view |> element("#stop-hub-anyway") |> render_click()
      assert render(view) =~ "the hub is stopping"
      assert_receive :stopped, 1_000
    end
  end

  test "the hub's end quits its kiri, which leaves no socket behind", c do
    if c.pty do
      assert {:ok, sock, true} = Projects.open(c.proj)
      assert File.exists?(sock)
      # Unsaved too: the hub's `quit` asked first (or was forced).
      editor = Raw.start!(sock)
      {:ok, _} = Raw.call(editor, "open", %{path: "a.txt"})
      {:ok, _} = Raw.call(editor, "set_lines", %{path: "a.txt", start: 0, end: 1, lines: ["delta"]})
      stop_supervised!(Projects)
      refute File.exists?(sock)
      assert File.read!(Path.join(c.proj, "a.txt")) == "alpha\n"
    end
  end

  test "at its start, the sockets of hubs gone that nothing answers are removed", c do
    dir = Path.join(c.dir, "socks")
    File.mkdir_p!(dir)
    # A pid gone, and one running.
    {out, 0} = System.cmd("sh", ["-c", "sh -c 'echo $$'"])
    gone = String.trim(out)
    port = Port.open({:spawn_executable, System.find_executable("sleep")}, [:binary, args: ["30"]])
    {:os_pid, running} = Port.info(port, :os_pid)
    on_exit(fn -> System.cmd("kill", ["#{running}"]) end)

    names = ["hub-#{gone}-1.sock", "hub-#{gone}-2.sock", "hub-#{running}-1.sock", "hub-0123abcd.sock", "1.sock"]
    for n <- names, do: File.write!(Path.join(dir, n), "")

    start_supervised!({Projects, name: :swept, file: Path.join(c.dir, "swept.json"), dir: dir}, id: :swept)
    assert Enum.sort(File.ls!(dir)) == Enum.sort(["hub-#{running}-1.sock", "hub-0123abcd.sock", "1.sock"])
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

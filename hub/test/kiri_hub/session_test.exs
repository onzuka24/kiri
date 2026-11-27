defmodule KiriHub.Kiri.SessionTest do
  use KiriHub.KiriCase, async: false

  alias KiriHub.Kiri.{Finder, Session, Watcher}
  alias KiriHub.Test.Raw

  setup do
    dir = tmp_dir!()
    File.write!(Path.join(dir, "a.txt"), "alpha\nbeta\n")
    {:ok, dir: dir, kiri: start_kiri(dir)}
  end

  defp agent(kiri) do
    a = Raw.start!(kiri.socket)
    {:ok, _} = Raw.call(a, "hello", %{name: "alice"})
    a
  end

  defp hubs(agent) do
    {:ok, %{"agents" => agents}} = Raw.call(agent, "agents")
    Enum.filter(agents, &(&1["name"] == "kiri hub"))
  end

  test "joins as one viewer, and hands out edits and saves", %{kiri: k} do
    start_supervised!({Session, socket: k.socket})
    Phoenix.PubSub.subscribe(KiriHub.PubSub, Session.topic(k.socket))
    alice = agent(k)
    assert [%{"role" => "viewer"}] = hubs(alice)

    {:ok, _} =
      Raw.call(alice, "edit", %{path: "a.txt", start: %{line: 0, col: 0}, end: %{line: 0, col: 5}, text: "ALPHA"})

    assert_receive {:kiri, _, {:changed, st}}, 2_000
    assert Enum.any?(st["buffers"], &(&1["path"] == "a.txt" and &1["modified"]))
    assert_receive {:kiri, _, {:agents, _}}, 2_000

    # A save moves no version and kiri tells nothing: the hub finds it.
    {:ok, _} = Raw.call(alice, "save", %{path: "a.txt"})
    assert_receive {:kiri, _, {:saved, "a.txt"}}, 3_000
  end

  test "asks for the deep fog at most every 2 seconds", %{kiri: k} do
    pid = start_supervised!({Session, socket: k.socket})
    Phoenix.PubSub.subscribe(KiriHub.PubSub, Session.topic(k.socket))
    alice = agent(k)
    {:ok, _} = Raw.call(alice, "fog", %{enter: true})
    assert_receive {:kiri, _, {:fog, %{"deepfog" => true}}}, 3_000

    before = Session.stats(pid).fog_asked

    for _ <- 1..15 do
      {:ok, _} = Raw.call(alice, "insert", %{path: "a.txt", at: %{line: 0, col: 0}, text: "x"})
      Process.sleep(200)
    end

    assert (Session.stats(pid).fog_asked - before) in 1..2
    assert_receive {:kiri, _, {:fog, %{"deepfog" => true, "files" => [_ | _]}}}, 3_000

    {:ok, _} = Raw.call(alice, "fog", %{clear: true})
    assert_receive {:kiri, _, {:fog, %{"deepfog" => false}}}, 3_000
  end

  test "follows the kiri of its directory, and the next one when it ends", %{dir: dir, kiri: k} do
    Phoenix.PubSub.subscribe(KiriHub.PubSub, "kiri:sessions")
    start_supervised!({Watcher, name: :watcher_test, cwd: dir, state_dir: Path.join(dir, "state/kiri"), every: 100})
    assert_receive {:session, :up, sock}, 3_000
    assert Finder.real(sock) == Finder.real(k.socket)
    assert Watcher.current(:watcher_test) == sock

    stop_kiri(k)
    assert_receive {:session, :down, ^sock}, 3_000
    assert Watcher.current(:watcher_test) == nil

    k2 = start_kiri(dir, "k2.sock")
    assert_receive {:session, :up, sock2}, 5_000
    assert Finder.real(sock2) == Finder.real(k2.socket)
  end

  test "a hub of one kiri's ends when that kiri ends (#182)", %{dir: dir, kiri: k} do
    me = self()
    stop = fn -> send(me, :hub_stopped) end
    opts = [name: :watcher_once, cwd: dir, state_dir: Path.join(dir, "state/kiri"), every: 100, once: true, stop: stop]
    start_supervised!({Watcher, opts})
    wait_until(fn -> Watcher.current(:watcher_once) != nil end, 3_000)
    refute_received :hub_stopped
    stop_kiri(k)
    assert_receive :hub_stopped, 3_000

    # Its kiri gone before it was found: nothing to wait for.
    gone = Path.join(dir, "gone.sock")
    opts = [name: :watcher_gone, cwd: Path.join(dir, "none"), state_dir: Path.join(dir, "none"), socket: gone]
    start_supervised!(Supervisor.child_spec({Watcher, opts ++ [every: 100, once: true, stop: stop]}, id: :gone))
    assert_receive :hub_stopped, 3_000
  end

  test "the door for tools: subscribe, read, refuse the rest; one connection to kiri", %{dir: dir, kiri: k} do
    start_supervised!({Watcher, name: :watcher_tools, cwd: dir, state_dir: Path.join(dir, "state/kiri"), every: 100})
    path = Path.join(dir, "hub.sock")
    start_supervised!({KiriHub.ToolSocket, name: :tools_test, path: path, watcher: :watcher_tools})
    wait_until(fn -> Watcher.current(:watcher_tools) != nil end, 3_000)

    tools = for _ <- 1..3, do: Raw.start!(path)

    for t <- tools do
      assert {:ok, %{"state" => %{"buffers" => [_ | _]}, "agents" => _, "fog" => %{"deepfog" => false}}} =
               Raw.call(t, "subscribe")
    end

    alice = agent(k)
    assert [_] = hubs(alice)

    {:ok, _} =
      Raw.call(alice, "edit", %{path: "a.txt", start: %{line: 0, col: 0}, end: %{line: 0, col: 5}, text: "ALPHA"})

    for t <- tools, do: assert(%{"buffers" => _, "socket" => _} = Raw.note(t, "changed", 2_000))

    [t | _] = tools
    assert {:ok, %{"text" => "ALPHA\nbeta"}} = Raw.call(t, "get_text", %{path: "a.txt"})
    assert {:ok, %{"deepfog" => false}} = Raw.call(t, "fog")
    assert {:error, %{"code" => 403}} = Raw.call(t, "ex", %{cmd: "!touch x"})
    assert {:error, %{"code" => 403}} = Raw.call(t, "fog", %{enter: true})
    # A view's or a doc's key in the registry is not a session.
    {:ok, _} = Registry.register(KiriHub.Kiri.Registry, {:doc, "x.sock", "/x"}, nil)
    # A page's view of the session is in the same registry: not a session.
    assert KiriHub.View.join(Watcher.current(:watcher_tools)) != nil
    assert {:ok, %{"sessions" => [s], "current" => current}} = Raw.call(t, "sessions")
    assert is_binary(s)
    assert is_binary(current)
    refute File.exists?(Path.join(dir, "x"))

    {:ok, _} = Raw.call(alice, "save", %{path: "a.txt"})
    assert %{"path" => "a.txt"} = Raw.note(t, "saved", 3_000)

    stop_kiri(k)
    assert %{"socket" => _} = Raw.note(t, "gone", 3_000)
  end
end

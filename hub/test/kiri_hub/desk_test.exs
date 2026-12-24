defmodule KiriHub.DeskTest do
  # The desk (#192) of a real kiri, its terminals on kiri-hub's pty (see
  # term_test.exs). The shell is /bin/sh, or a stand-in that only shows what
  # is typed into it (so that the grid's `claude` lines start nothing).
  use KiriHub.KiriCase, async: false

  alias KiriHub.{Desk, Term}
  alias KiriHub.Kiri.Session
  alias KiriHub.Test.Raw

  setup do
    unless File.exists?(Term.program()) do
      if System.get_env("CI"), do: flunk("no kiri-hub at #{Term.program()}: cargo build --release")
    end

    dir = tmp_dir!()
    File.write!(Path.join(dir, "a.txt"), "alpha\n")
    shown = Path.join(dir, "shown")
    File.write!(shown, "#!/bin/sh\nexec cat\n")
    File.chmod!(shown, 0o755)
    kiri = start_kiri(dir)
    start_supervised!({Session, socket: kiri.socket})
    on_exit(fn -> Application.delete_env(:kiri_hub, :desk) end)
    {:ok, kiri: kiri, dir: dir, shown: shown, pty: File.exists?(Term.program())}
  end

  defp desk(c, conf) do
    Application.put_env(:kiri_hub, :desk, conf)
    Phoenix.PubSub.subscribe(KiriHub.PubSub, Desk.topic(c.kiri.socket))
    panels = Desk.join(c.kiri.socket)
    on_exit(fn -> stop(c.kiri.socket) end)
    panels
  end

  # (The desk may be ending with its kiri already.)
  defp stop(socket) do
    case Registry.lookup(KiriHub.Kiri.Registry, {:desk, socket}) do
      [{pid, _}] -> GenServer.stop(pid)
      [] -> :ok
    end
  catch
    :exit, _ -> :ok
  end

  # What terminal `id` has shown, once `text` is in it.
  defp shown(c, id, text) do
    out = fn ->
      case Term.attach(c.kiri.socket, id) do
        {:ok, out, _, _} -> out
        nil -> ""
      end
    end

    wait_until(fn -> String.contains?(out.(), text) end, 5_000)
    out.()
  end

  test "at first, the grid's seven cells, typed as the grid types them", c do
    if c.pty do
      # (The grid's seven are a kiri the hub started's, #195: asked for here.)
      panels = desk(c, layout: :grid, agents: "claude, agy --x", shell: c.shown)

      assert Enum.map(panels, &{&1.kind, &1.title}) == [
               {"agent", "1 claude"},
               {"agent", "2 agy"},
               {"agent", "3 agy"},
               {"agent", "4 agy"},
               {"editor", "edit a.txt"},
               {"status", "S status"},
               {"lookout", "L lookout"}
             ]

      [p1, p2 | _] = panels
      shown(c, p1.id, "KIRI_CELL=1 KIRI_AGENT=claude claude")
      shown(c, p2.id, "KIRI_CELL=2 KIRI_AGENT=agy agy --x")
      # The status is the hub's page, no terminal.
      assert %{cell: "S"} = status = Enum.at(panels, 5)
      assert Term.attach(c.kiri.socket, status.id) == nil
      shown(c, Enum.at(panels, 6).id, "KIRI_CELL=L KIRI_ROLE=lookout claude --agent kiri:kiri-lookout")
      # Side by side, above and below, within the desk.
      assert Enum.all?(panels, &(&1.x >= 0 and &1.x + &1.w <= 1 and &1.y >= 0 and &1.y + &1.h <= 1))
    end
  end

  test "the first agents go on with the desk's conversations; the record follows kiri's agents", c do
    if c.pty do
      record = Path.join(c.dir, ".kiri/desk.json")
      File.mkdir_p!(Path.dirname(record))
      cells = %{"1" => %{"agent" => "claude", "session_id" => "s-1"}, "2" => %{"agent" => "agy", "session_id" => "s-2"}}
      lookout = %{"agent" => "claude", "session_id" => "it's"}
      File.write!(record, Jason.encode!(%{"cells" => Map.put(cells, "L", lookout)}))
      panels = desk(c, layout: :grid, agents: "claude, agy --x", shell: c.shown)
      [p1, p2 | _] = panels
      shown(c, p1.id, "KIRI_CELL=1 KIRI_AGENT=claude claude --resume 's-1'")
      # Another kind of agent starts anew.
      refute shown(c, p2.id, "KIRI_CELL=2 KIRI_AGENT=agy agy --x") =~ "--resume"
      shown(c, Enum.at(panels, 6).id, "KIRI_ROLE=lookout claude --agent kiri:kiri-lookout --resume 'it'\\''s'")
      # A conversation whose file is not there (never given a prompt) starts anew.
      gone = %{"agent" => "claude", "session_id" => "x", "transcript" => Path.join(c.dir, "x.jsonl")}
      assert Desk.resumed("claude", gone) == "claude"
      File.write!(gone["transcript"], "{}\n")
      assert Desk.resumed("claude", gone) == "claude --resume 'x'"
      # One added on the page starts anew.
      {:ok, a} = Desk.add(c.kiri.socket, "agent", cmd: "claude")
      refute shown(c, a, "KIRI_CELL=5 KIRI_AGENT=claude claude") =~ "--resume"

      # The hooks tell kiri: the desk's cells (`place`) are recorded, the grid's are not.
      raw = Raw.start!(c.kiri.socket)
      # An agent's process each (kiri forgets the sessions of processes gone).
      alive = fn ->
        {:os_pid, pid} = Port.open({:spawn_executable, "/bin/sleep"}, args: ["30"]) |> Port.info(:os_pid)
        pid
      end

      [a, b, g] = [alive.(), alive.(), alive.()]
      state = &Raw.call(raw, "agent_state", Map.merge(%{agent_pid: &1, agent: "claude", state: "reply"}, &2))
      {:ok, _} = state.(a, %{session_id: "s-1b", cell: "1", place: "desk"})
      read = fn -> Desk.read_record(c.dir) end
      wait_until(fn -> read.()["1"]["session_id"] == "s-1b" end, 3_000)
      assert read.()["2"] == cells["2"]
      {:ok, _} = state.(g, %{session_id: "g-1", cell: "1"})
      {:ok, _} = state.(b, %{session_id: "s-3", cell: "3", place: "desk"})
      wait_until(fn -> read.()["3"] != nil end, 3_000)
      assert read.()["1"]["session_id"] == "s-1b"
      # The lookout's cell: a Claude Code that is no lookout (started there by
      # hand) is not recorded; a lookout is, with its file of the conversation.
      [p, l] = [alive.(), alive.()]
      {:ok, _} = state.(p, %{session_id: "plain", cell: "L", place: "desk"})
      {:ok, _} = state.(a, %{session_id: "s-1c", cell: "1", place: "desk"})
      wait_until(fn -> read.()["1"]["session_id"] == "s-1c" end, 3_000)
      assert read.()["L"] == lookout
      {:ok, _} = state.(p, %{state: "ended"})
      look = Raw.start!(c.kiri.socket)
      {:ok, _} = Raw.call(look, "hello", %{name: "lookout", role: "lookout", agent_pid: l, agent: "claude"})
      {:ok, _} = state.(l, %{session_id: "s-L", cell: "L", place: "desk", transcript: "/c/s-L.jsonl"})
      wait_until(fn -> read.()["L"]["session_id"] == "s-L" end, 3_000)
      assert read.()["L"]["transcript"] == "/c/s-L.jsonl"
      # Its agent ended: out.
      {:ok, _} = state.(b, %{state: "ended"})
      wait_until(fn -> read.()["3"] == nil end, 3_000)
      assert Map.keys(read.()) == ["1", "2", "L"]
    end
  end

  test "panels added, moved, hidden, filled, closed; a terminal is this kiri's", c do
    if c.pty do
      assert desk(c, layout: :none, shell: "/bin/sh") == []
      sock = c.kiri.socket

      {:ok, a} = Desk.add(sock, "agent", cmd: "echo \"at=$KIRI_SOCKET\"")
      assert_receive {:desk, [%{id: ^a, kind: "agent", cell: "1", title: "1 echo"}]}
      shown(c, a, "at=#{sock}")
      # The cell's shell knows its cell, for an agent started by hand after
      # the one typed has quit (its conversation goes in the record).
      Term.input(sock, a, "echo cell-${KIRI_CELL:-none}-\r")
      shown(c, a, "cell-1-")

      {:ok, e} = Desk.add(sock, "editor")
      assert_receive {:desk, [_, %{id: ^e, path: nil, title: "edit"}]}
      :ok = Desk.open(sock, e, "a.txt")
      assert_receive {:desk, [_, %{id: ^e, path: "a.txt", title: "edit a.txt"}]}

      :ok = Desk.place(sock, a, %{"x" => 0.1, "y" => 0.2, "w" => 0.3, "h" => 0.01})
      assert_receive {:desk, [%{x: 0.1, y: 0.2, w: 0.3, h: 0.05} | _]}
      assert {:error, _} = Desk.place(sock, a, %{"x" => "far"})

      :ok = Desk.set(sock, a, %{"min" => true})
      assert_receive {:desk, [%{min: true} | _]}
      :ok = Desk.set(sock, a, %{"max" => true})
      assert_receive {:desk, [%{min: false, max: true, z: z} | _]}
      :ok = Desk.front(sock, e)
      assert_receive {:desk, [_, %{z: ze}]}
      assert ze > z

      {:ok, s} = Desk.add(sock, "shell")
      assert_receive {:desk, [_, _, %{id: ^s, title: "shell 1", cell: nil}]}
      Term.input(sock, s, "echo shell-$((40+2)) cell-${KIRI_CELL:-none}-\r")
      shown(c, s, "shell-42 cell-none-")

      :ok = Desk.close(sock, a)
      assert_receive {:desk, [%{id: ^e}, %{id: ^s}]}
      Process.sleep(100)
      assert Term.attach(sock, a) == nil
      assert {:error, _} = Desk.close(sock, a)
    end
  end

  test "the status brings a cell's panel up, out of the dock; a file opens in an editor's panel", c do
    if c.pty do
      desk(c, layout: :none, shell: c.shown)
      sock = c.kiri.socket
      {:ok, a1} = Desk.add(sock, "agent")
      {:ok, _a2} = Desk.add(sock, "agent")
      {:ok, l} = Desk.add(sock, "lookout")
      :ok = Desk.set(sock, a1, %{"min" => true})
      flush()

      assert {:ok, ^a1} = Desk.goto(sock, "1")
      assert_receive {:desk, panels}
      assert_receive {:desk_focus, ^a1}
      [p1, p2, _] = panels
      assert p1.min == false and p1.z > p2.z
      assert {:ok, ^l} = Desk.goto(sock, "L")
      assert {:error, _} = Desk.goto(sock, "9")

      # A file: a new editor's panel at the line; again: the same panel, at another line.
      assert {:ok, e} = Desk.edit(sock, "a.txt", 3)
      assert_receive {:desk_focus, ^e}
      assert %{kind: "editor", path: "a.txt", line: 3} = Enum.find(Desk.join(sock), &(&1.id == e))
      assert {:ok, ^e} = Desk.edit(sock, "a.txt", 7)
      assert %{line: 7} = Enum.find(Desk.join(sock), &(&1.id == e))
      assert {:ok, ^e} = Desk.edit(sock, "a.txt")
      assert %{line: 7} = Enum.find(Desk.join(sock), &(&1.id == e))

      # A status of its own: no terminal, closed without one.
      {:ok, s} = Desk.add(sock, "status")
      assert %{cell: "S", title: "S status"} = Enum.find(Desk.join(sock), &(&1.id == s))
      assert :ok = Desk.close(sock, s)
    end
  end

  test "a memo: a new empty file under .kiri/memo, in an editor's panel in front (#199)", c do
    desk(c, layout: :none)
    sock = c.kiri.socket
    assert {:ok, m1} = Desk.memo(sock)
    assert_receive {:desk_focus, ^m1}
    assert {:ok, m2} = Desk.memo(sock)
    [p1, p2] = Desk.join(sock)
    assert %{id: ^m1, kind: "editor", path: ".kiri/memo/" <> name1, title: "memo " <> _} = p1
    assert %{id: ^m2, path: ".kiri/memo/" <> name2} = p2
    # Two in one second are two files; none is written over.
    assert name1 != name2
    assert File.read!(Path.join(c.dir, p1.path)) == ""
    assert File.read!(Path.join(c.dir, p2.path)) == ""
    assert Desk.memo?(p1.path) and not Desk.memo?("a.txt") and not Desk.memo?(".kiri/lookout.md")
  end

  test "a drawing: a new file of shapes under .kiri/sketch, in a drawing's panel in front (#265)", c do
    desk(c, layout: :none)
    sock = c.kiri.socket
    assert {:ok, d1} = Desk.draw(sock)
    assert_receive {:desk_focus, ^d1}
    assert {:ok, d2} = Desk.draw(sock)
    [p1, p2] = Desk.join(sock)
    assert %{id: ^d1, kind: "draw", path: ".kiri/sketch/" <> name1, title: "draw " <> _} = p1
    assert %{id: ^d2, path: ".kiri/sketch/" <> name2} = p2
    # Two in one second are two files; none is written over.
    assert name1 != name2 and String.ends_with?(name1, ".json")
    assert %{"shapes" => []} = Jason.decode!(File.read!(Path.join(c.dir, p1.path)))

    # Its files: the shapes and the picture beside them; another panel has none.
    png = Path.rootname(p1.path) <> ".png"
    assert {:ok, json_abs, png_abs, {json, ^png}} = Desk.sketch(sock, d1)
    assert json == p1.path and String.ends_with?(json_abs, "/" <> json) and File.exists?(json_abs)
    assert png_abs == Path.rootname(json_abs) <> ".png"
    {:ok, s} = Desk.add(sock, "status")
    assert {:error, _} = Desk.sketch(sock, s)
    assert {:error, _} = Desk.sketch(sock, "p99")
    # Not a terminal: closed without one.
    assert :ok = Desk.close(sock, d2)
  end

  test "the AI services to pick: the built-in ones, then KIRI_HUB_AGENTS' others (#200)" do
    Application.put_env(:kiri_hub, :desk, agents: "claude --model x, aider --y, aider --y")
    assert Enum.map(Desk.services(), & &1.cmd) == ["claude", "agy", "codex", "aider --y"]
  end

  defp flush do
    receive do
      _ -> flush()
    after
      0 -> :ok
    end
  end

  test "the desk goes with its kiri, and its terminals with it", c do
    if c.pty do
      desk(c, layout: :none, shell: "/bin/sh")
      {:ok, s} = Desk.add(c.kiri.socket, "shell")
      [{desk, _}] = Registry.lookup(KiriHub.Kiri.Registry, {:desk, c.kiri.socket})
      ref = Process.monitor(desk)
      stop_kiri(c.kiri)
      assert_receive {:DOWN, ^ref, :process, _, _}, 5_000
      Process.sleep(100)
      assert Term.attach(c.kiri.socket, s) == nil
    end
  end
end

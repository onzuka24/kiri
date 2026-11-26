defmodule KiriHub.Kiri.FinderTest do
  use ExUnit.Case, async: true

  alias KiriHub.Kiri.{Conn, Finder}

  setup do
    dir = Path.join(System.tmp_dir!(), "kf-#{System.unique_integer([:positive])}")
    File.mkdir_p!(Path.join(dir, "state/sessions"))
    on_exit(fn -> File.rm_rf(dir) end)
    {:ok, dir: dir, sessions: Path.join(dir, "state/sessions")}
  end

  # A program answering at `path`, for as long as the test runs.
  defp listen(path) do
    {:ok, l} = :gen_tcp.listen(0, [:binary, ifaddr: {:local, path}, active: false])
    l
  end

  defp session(sessions, name, cwd, socket, started) do
    File.write!(
      Path.join(sessions, name <> ".json"),
      Jason.encode!(%{cwd: cwd, socket: socket, pid: 1, started: started})
    )
  end

  test "the closest session, then the newest; one that does not answer is skipped", c do
    project = Path.join(c.dir, "p/sub")
    File.mkdir_p!(project)
    File.mkdir_p!(Path.join(c.dir, "other"))
    for s <- ~w(a b d), do: listen(Path.join(c.dir, s <> ".sock"))
    session(c.sessions, "1", Path.join(c.dir, "p"), Path.join(c.dir, "a.sock"), 1)
    session(c.sessions, "2", Path.join(c.dir, "p"), Path.join(c.dir, "b.sock"), 2)
    session(c.sessions, "3", project, Path.join(c.dir, "c.sock"), 3)
    session(c.sessions, "4", Path.join(c.dir, "other"), Path.join(c.dir, "d.sock"), 4)
    assert Finder.find_in(c.sessions, project) == Path.join(c.dir, "b.sock")

    listen(Path.join(c.dir, "c.sock"))
    assert Finder.find_in(c.sessions, project) == Path.join(c.dir, "c.sock")
    assert Finder.find_in(c.sessions, c.dir) == nil
  end

  test "KIRI_SOCKET first, when a kiri answers there", c do
    File.mkdir_p!(Path.join(c.dir, "p"))
    listen(Path.join(c.dir, "a.sock"))
    listen(Path.join(c.dir, "given.sock"))
    session(c.sessions, "1", Path.join(c.dir, "p"), Path.join(c.dir, "a.sock"), 1)
    opts = [state_dir: Path.join(c.dir, "state")]
    given = Path.join(c.dir, "given.sock")
    assert Finder.find(Path.join(c.dir, "p"), [socket: given] ++ opts) == given
    gone = Path.join(c.dir, "gone.sock")
    assert Finder.find(Path.join(c.dir, "p"), [socket: gone] ++ opts) == Path.join(c.dir, "a.sock")
  end

  test "a socket's path longer than 100 bytes is reached through a link", c do
    short = Path.join(c.dir, "s.sock")
    listen(short)
    long = Path.join([c.dir, String.duplicate("d", 60), String.duplicate("e", 40), "x.sock"])
    assert byte_size(long) > 100
    File.mkdir_p!(Path.dirname(long))
    File.ln_s!(short, long)
    assert Conn.answers?(long)
  end

  test "lines: complete ones, and what is left" do
    assert Conn.lines("a\nb\n\nc") == {["a", "b"], "c"}
    assert Conn.lines("") == {[], ""}
  end
end

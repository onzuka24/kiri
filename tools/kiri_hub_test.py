"""Tests of kiri-hub (#182, src/bin/kiri-hub.rs) with a fake `mix` and a fake
opener: no Elixir is needed. The hub it starts is the fake one, in a
temporary hub/ (with mix.exs and deps/) given as KIRI_HUB_HOME: a kiri's own
hub, the hub of every kiri, a project in it (`kiri-hub DIR`, #195), `:Hub`
opening a kiri's desk there, and Ctrl-C that keeps unsaved edits. Also
`kiri-hub pty` (#192), and `kiri-hub pair` (#250) with a fake `osascript`
(nothing comes to the front).

    cargo build --release && python3 tools/kiri_hub_test.py target/release/kiri-hub
"""

import json
import os
import select
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time

# A fake `mix phx.server`: the hub's tools' socket, writing its environment
# and where it was started. It answers `url` (`page` /all), `project` (the
# directory's desk; written to `projects`), `desk` (a kiri it follows: a
# socket named followed.sock) and `quit` (refused while the file `unsaved`
# is there, unless `force`; else it ends).
FAKE_MIX = r'''#!/usr/bin/env python3
import json, os, socket, sys
assert sys.argv[1:] == ["phx.server"], sys.argv
d = os.environ["FAKE_DIR"]
with open(os.path.join(d, "starts"), "a") as f:
    f.write(json.dumps({k: os.environ.get(k) for k in ("KIRI_HUB_SOCKET", "KIRI_HUB_PORT", "KIRI_HUB_ONCE", "KIRI_HUB_DIR", "KIRI_HUB_PTY", "KIRI_SOCKET")} | {"cwd": os.getcwd()}) + "\n")
print("fake hub log", flush=True)
s = socket.socket(socket.AF_UNIX)
s.bind(os.environ["KIRI_HUB_SOCKET"])
s.listen()
while True:
    c, _ = s.accept()
    line = c.makefile().readline()
    # (A connection that asks nothing: whether a hub answers, kiri-hub --stop.)
    if not line.strip():
        c.close()
        continue
    req = json.loads(line)
    m, p = req["method"], req.get("params") or {}
    out, end = {"result": {}}, False
    if m == "url":
        out = {"result": {"url": "http://127.0.0.1:5555/all?t=k" if p.get("page") == "/all" else "http://127.0.0.1:5555/?t=k"}}
    elif m == "project":
        with open(os.path.join(d, "projects"), "a") as f:
            f.write(p["dir"] + "\n")
        out = {"result": {"url": "http://127.0.0.1:5555/desk?t=k&s=P", "started": True}}
    elif m == "desk":
        if p["socket"].endswith("followed.sock"):
            out = {"result": {"url": "http://127.0.0.1:5555/desk?t=k&s=F"}}
        else:
            out = {"error": {"code": 404, "message": "not followed"}}
    elif m == "quit":
        if os.path.exists(os.path.join(d, "unsaved")) and not p.get("force"):
            out = {"error": {"code": 409, "message": "unsaved in the kiri the hub started: /p/a.txt"}}
        else:
            end = True
    c.sendall((json.dumps(out | {"id": req.get("id")}) + "\n").encode())
    c.close()
    if end:
        os.remove(os.environ["KIRI_HUB_SOCKET"])
        sys.exit(0)
'''

URL = "http://127.0.0.1:5555/?t=k"
ALL = "http://127.0.0.1:5555/all?t=k"
DESK = "http://127.0.0.1:5555/desk?t=k&s=P"


def fnv(s):
    h = 0xcbf29ce484222325
    for b in s.encode():
        h = ((h ^ b) * 0x100000001b3) % (1 << 64)
    return h


def setup(binary):
    d = tempfile.mkdtemp(prefix="kh")
    hub = os.path.join(d, "hub")
    os.makedirs(os.path.join(hub, "deps"))
    open(os.path.join(hub, "mix.exs"), "w").close()
    bindir = os.path.join(d, "path")
    os.makedirs(bindir)
    mix = os.path.join(bindir, "mix")
    with open(mix, "w") as f:
        f.write(FAKE_MIX)
    os.chmod(mix, 0o755)
    opener = os.path.join(d, "opener")
    with open(opener, "w") as f:
        f.write(f'printf %s "$1" > {d}/opened.tmp && mv {d}/opened.tmp {d}/opened\n')
    tmp = os.path.join(d, "t")
    os.makedirs(tmp)
    return {"dir": d, "hub": hub, "bin": os.path.abspath(binary), "opener": opener, "tmp": tmp, "path": f"{bindir}:/usr/bin:/bin"}


def run(t, *args, env=None, wait=True):
    e = dict(os.environ, PATH=t["path"], TMPDIR=t["tmp"], FAKE_DIR=t["dir"], KIRI_HUB_HOME=t["hub"], KIRI_HUB_OPENER=f"sh {t['opener']}")
    for k in ("KIRI_SOCKET", "KIRI_HUB_SOCKET", "KIRI_HUB_PORT", "KIRI_HUB_DIR", "SSH_CONNECTION"):
        e.pop(k, None)
    e.update(env or {})
    cmd = [t["bin"], *args]
    if not wait:
        return subprocess.Popen(cmd, env=e, cwd=t["dir"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)
    return subprocess.run(cmd, env=e, cwd=t["dir"], capture_output=True, text=True, timeout=30)


def starts(t):
    p = os.path.join(t["dir"], "starts")
    return [json.loads(l) for l in open(p)] if os.path.exists(p) else []


def opened(t, timeout=10):
    p = os.path.join(t["dir"], "opened")
    end = time.time() + timeout
    while not os.path.exists(p) and time.time() < end:
        time.sleep(0.05)
    with open(p) as f:
        url = f.read()
    os.remove(p)
    return url


def kill_hubs(t):
    """Stop the fake hubs this test started (they run its own `mix`)."""
    subprocess.run(["pkill", "-f", os.path.join(t["dir"], "path", "mix")], check=False)


def pty(binary):
    """`kiri-hub pty` (#192): a command on a pseudo-terminal, framed both
    ways; the size changes, the typed bytes go in, the exit code comes out;
    and the command is hung up when the hub's end closes."""
    def exact(p, n, until):
        data = b""
        while len(data) < n:
            if until and not select.select([p.stdout], [], [], max(0, until - time.time()))[0]:
                raise AssertionError(f"nothing more came in time: {data!r}")
            if not (chunk := p.stdout.read(n - len(data))):
                break
            data += chunk
        return data

    def frames(p, want=None):
        """The output to its end, or (with `want`) till `want` shows."""
        out, until = b"", want and time.time() + 5
        while len(head := exact(p, 4, until)) == 4:
            out += exact(p, int.from_bytes(head, "big"), until)
            if want and want in out:
                break
        return out

    def send(p, data):
        p.stdin.write(len(data).to_bytes(4, "big") + data)
        p.stdin.flush()

    p = subprocess.Popen([binary, "pty", "--cols", "100", "--rows", "30", "--", "/bin/sh", "-c",
                          "stty size; read x; stty size; echo got $x; exit 3"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                         bufsize=0)
    # The first size shows before the change (a fixed wait lost it on a busy machine).
    out = frames(p, b"30 100")
    send(p, b"\x01" + (120).to_bytes(2, "big") + (40).to_bytes(2, "big"))
    time.sleep(0.1)
    send(p, b"\x00hello\r")
    out += frames(p)
    assert p.wait(timeout=5) == 3, out
    assert b"30 100" in out and b"40 120" in out and b"got hello" in out, out
    # The hub goes: the command is hung up (no `exit` of its own).
    p = subprocess.Popen([binary, "pty", "--", "/bin/sh", "-c", "echo up; sleep 30"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    time.sleep(0.3)
    p.stdin.close()
    assert p.wait(timeout=5) == 128 + 1, "hung up"
    assert b"up" in frames(p)
    # (stdin kept open: its end would hang the command up first.)
    p = subprocess.Popen([binary, "pty", "--", "/nowhere/at/all"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    assert p.wait(timeout=5) == 127 and b"cannot run" in frames(p)
    p.stdin.close()
    r = subprocess.run([binary, "pty"], capture_output=True, text=True)
    assert r.returncode == 2 and "no command" in r.stderr, r
    print("kiri-hub pty: ok")


# A fake `osascript` for `kiri-hub pair`: the script on stdin goes to the file
# `scripts` (after a line `---`); the first one (what is in front, or every
# tab of Chrome's for --all) is answered with the file `front`, the others
# with nothing.
FAKE_OSASCRIPT = r'''#!/usr/bin/env python3
import os, sys
d = os.environ["FAKE_DIR"]
script = sys.stdin.read()
with open(os.path.join(d, "scripts"), "a") as f:
    f.write("---\n" + script)
if "path to frontmost application" in script or "every window" in script:
    sys.stdout.write(open(os.path.join(d, "front")).read())
'''


def pair(binary):
    """`kiri-hub pair` (#250): the scripts it runs for what is in front."""
    d = tempfile.mkdtemp(prefix="kp")
    try:
        osa = os.path.join(d, "osascript")
        with open(osa, "w") as f:
            f.write(FAKE_OSASCRIPT)
        os.chmod(osa, 0o755)
        proj = os.path.join(d, "myproj")
        os.makedirs(os.path.join(proj, "src"))
        sessions = os.path.join(d, "state", "kiri", "sessions")
        os.makedirs(sessions)
        # A kiri that runs (this process) and one that does not.
        with open(os.path.join(sessions, "1.json"), "w") as f:
            json.dump({"cwd": proj, "pid": os.getpid(), "socket": os.path.join(d, "k.sock"), "started": 1}, f)
        with open(os.path.join(sessions, "2.json"), "w") as f:
            json.dump({"cwd": os.path.join(d, "gone"), "pid": 999999, "socket": os.path.join(d, "g.sock"), "started": 1}, f)
        hub_sock = os.path.join(d, "hub.sock")
        env = dict(os.environ, FAKE_DIR=d, KIRI_HUB_OSASCRIPT=osa, XDG_STATE_HOME=os.path.join(d, "state"), KIRI_HUB_SOCKET=hub_sock)

        def press(front, *args):
            with open(os.path.join(d, "front"), "w") as f:
                f.write(front)
            p = os.path.join(d, "scripts")
            if os.path.exists(p):
                os.remove(p)
            r = subprocess.run([binary, "pair", *args], env=env, capture_output=True, text=True, timeout=30)
            scripts = open(p).read().split("---\n")[2:] if os.path.exists(p) else []
            return r, scripts

        hub = "http://127.0.0.1:4000/desk?t=k"
        tabs = (f"7\t1\thttps://github.com/o/myproj\tIssues · o/myproj\n"
                f"7\t0\t{hub}\tother · desk\n"
                f"9\t0\t{hub}\tmyproj · desk\n"
                f"9\t1\thttps://example.com/\tnotes\n")
        # Ghostty in front, in a split under the project: its Chrome window
        # to the front, as it was left.
        r, s = press(f"ghostty\t/dev/ttys999\t{proj}/src\n" + tabs)
        assert r.returncode == 0, r
        assert len(s) == 1 and "first window whose id is 9" in s[0] and "active tab index" not in s[0], s
        # Chrome in front, the project's hub tab in its window: its kiri's terminal.
        r, s = press("chrome\n" + "\n".join(l for l in tabs.splitlines() if l.startswith("9")) + "\n")
        assert r.returncode == 0, r
        assert len(s) == 1 and f'whose working directory is "{proj}"' in s[0] and "focus t" in s[0], s
        r, s = press("chrome\n7\t1\thttps://github.com/o/myproj\tIssues · o/myproj\n")
        assert r.returncode == 1 and "no tab of the hub" in r.stderr and s == [], r
        # No Chrome window for the project, no hub: said.
        r, s = press(f"ghostty\t/dev/ttys999\t{proj}\n")
        assert r.returncode == 1 and "no hub follows the kiri of myproj" in r.stderr and s == [], r
        # With the hub of every kiri: the project's desk in a new window.
        asked = []

        def hub_answers(url, press_args):
            """Press with a fake hub of every kiri answering `url` once (or
            the answer `url` is, a dict without its id)."""
            body = {"result": {"url": url}} if isinstance(url, str) else url
            srv = socket.socket(socket.AF_UNIX)
            srv.bind(hub_sock)
            srv.listen()

            def answer():
                c, _ = srv.accept()
                req = json.loads(c.makefile().readline())
                asked.append(req)
                c.sendall((json.dumps({"id": req["id"], **body}) + "\n").encode())
                c.close()

            th = threading.Thread(target=answer)
            th.start()
            try:
                return press(*press_args)
            finally:
                th.join(5)
                srv.close()
                os.remove(hub_sock)

        r, s = hub_answers(hub + "&s=P", [f"ghostty\t/dev/ttys999\t{proj}\n"])
        assert r.returncode == 0, r
        assert asked and asked[0]["method"] == "desk" and asked[0]["params"]["socket"] == os.path.join(d, "k.sock"), asked
        assert len(s) == 1 and "make new window" in s[0] and f'"{hub}&s=P"' in s[0], s
        # --all: the page of every kiri, its tab (the key need not be the same)
        # to the front in its window; a new window when none shows it.
        every = "http://127.0.0.1:4000/all?t=k"
        r, s = hub_answers(every, [tabs + "9\t0\thttp://127.0.0.1:4000/all?t=old\tkiri hub\n", "--all"])
        assert r.returncode == 0, r
        assert asked[-1]["method"] == "url" and asked[-1]["params"] == {"page": "/all"}, asked
        assert len(s) == 1 and "first window whose id is 9" in s[0] and "set active tab index of w to 3" in s[0], s
        r, s = hub_answers(every, [tabs, "--all"])
        assert r.returncode == 0, r
        assert len(s) == 1 and "make new window" in s[0] and f'"{every}"' in s[0], s
        r, s = press(tabs, "--all")
        assert r.returncode == 1 and "does not run" in r.stderr and s == [], r
        # From the page of every kiri in front: the kiri of the task manager's
        # current step (#251, the hub's `here`).
        all_front = f"chrome\n9\t1\t{every}\tkiri hub\n9\t0\t{hub}\tother · desk\n"
        here = {"result": {"socket": os.path.join(d, "k.sock"), "cwd": proj, "project": proj}}
        r, s = hub_answers(here, [all_front])
        assert r.returncode == 0, r
        assert asked[-1]["method"] == "here", asked
        assert len(s) == 1 and f'whose working directory is "{proj}"' in s[0] and "focus t" in s[0], s
        r, s = hub_answers({"error": {"code": 404, "message": "no step is current in the task manager"}}, [all_front])
        assert r.returncode == 1 and "no step is current" in r.stderr and s == [], r
        r, s = press(all_front)
        assert r.returncode == 1 and "does not run" in r.stderr and s == [], r
        # No kiri there, a kiri gone, another application.
        r, _ = press(f"ghostty\t/dev/ttys999\t{d}/gone\n")
        assert r.returncode == 1 and "no kiri works in" in r.stderr, r
        r, _ = press("other\tcom.apple.Safari\n")
        assert r.returncode == 1 and "neither Ghostty nor Chrome" in r.stderr, r
        r = subprocess.run([binary, "pair", "x"], env=env, capture_output=True, text=True)
        assert r.returncode == 2, r

        # kiri-hub draw (#261): the kiri of the window in front runs :Draw.
        def draw_with(front, body):
            """`kiri-hub draw` with `front` in front, a fake kiri on k.sock
            answering `body` (None: no kiri there): what it asked, and the run."""
            with open(os.path.join(d, "front"), "w") as f:
                f.write(front)
            got = []
            srv = None
            if body is not None:
                srv = socket.socket(socket.AF_UNIX)
                srv.bind(os.path.join(d, "k.sock"))
                srv.listen()

                def answer():
                    c, _ = srv.accept()
                    req = json.loads(c.makefile().readline())
                    got.append(req)
                    c.sendall((json.dumps({"id": req["id"], **body}) + "\n").encode())
                    c.close()

                th = threading.Thread(target=answer)
                th.start()
            try:
                r = subprocess.run([binary, "draw"], env=env, capture_output=True, text=True, timeout=30)
            finally:
                if srv:
                    th.join(5)
                    srv.close()
                    os.remove(os.path.join(d, "k.sock"))
            return got, r

        got, r = draw_with(f"ghostty\t/dev/ttys999\t{proj}/src\n", {"result": {}})
        assert r.returncode == 0, r
        assert got and got[0]["method"] == "ex" and got[0]["params"] == {"cmd": "Draw"}, got
        # From Chrome, the project's hub tab in front: the same kiri.
        got, r = draw_with(f"chrome\n9\t1\t{hub}\tmyproj · desk\n", {"result": {}})
        assert r.returncode == 0 and got[0]["params"] == {"cmd": "Draw"}, (got, r)
        got, r = draw_with(f"ghostty\t/dev/ttys999\t{proj}\n", {"error": {"code": 400, "message": "'drawprg': kiri-draw is not installed"}})
        assert r.returncode == 1 and "the kiri of myproj: 'drawprg': kiri-draw is not installed" in r.stderr, r
        got, r = draw_with(f"ghostty\t/dev/ttys999\t{proj}\n", None)
        assert r.returncode == 1 and "does not answer" in r.stderr, r
        got, r = draw_with("other\tcom.apple.Safari\n", None)
        assert r.returncode == 1 and "neither Ghostty nor Chrome" in r.stderr, r
        r = subprocess.run([binary, "draw", "x"], env=env, capture_output=True, text=True)
        assert r.returncode == 2, r
    finally:
        shutil.rmtree(d, ignore_errors=True)
    print("kiri-hub pair: ok")


def main():
    pty(sys.argv[1] if len(sys.argv) > 1 else "target/release/kiri-hub")
    pair(sys.argv[1] if len(sys.argv) > 1 else "target/release/kiri-hub")
    t = setup(sys.argv[1] if len(sys.argv) > 1 else "target/release/kiri-hub")
    try:
        kiri = os.path.join(t["dir"], "kiri.sock")
        open(kiri, "w").close()
        own = os.path.join(t["tmp"], "kiri", f"hub-{fnv(os.path.realpath(kiri)):016x}.sock")

        # Under a kiri, in the background: a hub of its own (a port the
        # system chooses, ending with that kiri), its log next to its socket.
        r = run(t, "--background", env={"KIRI_SOCKET": kiri})
        assert r.returncode == 0, r.stderr
        assert URL in r.stdout, r.stdout
        assert opened(t) == URL
        [s] = starts(t)
        assert s["KIRI_HUB_SOCKET"] == own and s["KIRI_HUB_PORT"] == "0" and s["KIRI_HUB_ONCE"] == "1", s
        assert os.path.realpath(s["KIRI_HUB_PTY"]) == os.path.realpath(t["bin"]), s
        assert os.path.realpath(s["cwd"]) == os.path.realpath(t["hub"]), s
        assert os.path.realpath(s["KIRI_HUB_DIR"]) == os.path.realpath(t["dir"]), s
        with open(own[:-5] + ".log") as f:
            assert "fake hub log" in f.read()

        # Again: the hub running is used, not started again.
        r = run(t, env={"KIRI_SOCKET": kiri})
        assert r.returncode == 0 and URL in r.stdout, r
        assert opened(t) == URL
        assert len(starts(t)) == 1
        # --no-open, and over ssh: the URL only.
        for args, extra in ((["--no-open"], {}), ([], {"SSH_CONNECTION": "1 2 3 4"})):
            r = run(t, *args, env={"KIRI_SOCKET": kiri, **extra})
            assert URL in r.stdout and not os.path.exists(os.path.join(t["dir"], "opened")), r

        # Without KIRI_SOCKET, in the foreground: the hub of every kiri (the
        # default socket and port, #153); its log in this terminal, its page
        # of every kiri opened once it answers, and kiri-hub waits for it.
        unsaved = os.path.join(t["dir"], "unsaved")
        proj = os.path.join(t["dir"], "proj")
        os.makedirs(proj)
        p = run(t, wait=False)
        try:
            assert opened(t) == ALL
            s = starts(t)[-1]
            assert s["KIRI_HUB_SOCKET"] == os.path.join(t["tmp"], "kiri", "hub.sock") and s["KIRI_HUB_PORT"] is None and s["KIRI_HUB_ONCE"] is None, s
            assert p.poll() is None, "kiri-hub waits for the hub in the foreground"

            # A project (#195): its desk, in the hub running.
            r = run(t, "proj")
            assert r.returncode == 0 and DESK in r.stdout, r
            assert opened(t) == DESK
            assert open(os.path.join(t["dir"], "projects")).read().split() == [os.path.realpath(proj)]
            assert len(starts(t)) == 2, "no hub started for a project"
            r = run(t, "nowhere")
            assert r.returncode == 1 and "not a directory" in r.stderr, r

            # Under a kiri that hub follows (`:Hub`): its desk there, no hub of its own.
            r = run(t, env={"KIRI_SOCKET": os.path.join(t["dir"], "followed.sock")})
            assert r.returncode == 0 and "/desk?t=k&s=F" in r.stdout, r
            assert opened(t) == "http://127.0.0.1:5555/desk?t=k&s=F"
            assert len(starts(t)) == 2

            # Ctrl-C asks the hub to quit; refused while a kiri it started has
            # unsaved buffers (said); a second Ctrl-C stops it anyway.
            open(unsaved, "w").close()
            os.killpg(p.pid, signal.SIGINT)
            time.sleep(1)
            assert p.poll() is None, "refused: the hub runs on"
            os.killpg(p.pid, signal.SIGINT)
            out, err = p.communicate(timeout=10)
            assert "unsaved in the kiri the hub started: /p/a.txt" in err and "Ctrl-C again" in err, err
        finally:
            if p.poll() is None:
                os.killpg(p.pid, 15)
                p.wait()

        # Nothing unsaved: one Ctrl-C stops it.
        os.remove(unsaved)
        p = run(t, wait=False)
        try:
            assert opened(t) == ALL
            os.killpg(p.pid, signal.SIGINT)
            assert p.wait(timeout=10) == 0
        finally:
            if p.poll() is None:
                os.killpg(p.pid, 15)
                p.wait()

        # --stop: the hub of every kiri, started in the background, asked to
        # quit; refused while a kiri it started has unsaved buffers (said,
        # and how to stop it anyway); --force stops it; then no hub runs.
        r = run(t, "--background")
        assert r.returncode == 0 and opened(t) == ALL, r
        root = os.path.join(t["tmp"], "kiri", "hub.sock")
        open(unsaved, "w").close()
        r = run(t, "--stop")
        assert r.returncode == 1 and "unsaved in the kiri the hub started: /p/a.txt" in r.stderr and "--force" in r.stderr, r
        assert os.path.exists(root), "refused: the hub runs on"
        r = run(t, "--stop", "--force")
        assert r.returncode == 0 and "the hub stopped" in r.stdout, r
        assert not os.path.exists(root)
        os.remove(unsaved)
        r = run(t, "--stop")
        assert r.returncode == 0 and "no hub runs" in r.stdout, r
        # Under a kiri: that kiri's own hub (the one started first, above).
        assert os.path.exists(own)
        r = run(t, "--stop", env={"KIRI_SOCKET": kiri})
        assert r.returncode == 0 and "the hub stopped" in r.stdout, r
        assert not os.path.exists(own)
        for args in (["--force"], ["--stop", "proj"], ["--stop", "--background"]):
            r = run(t, *args)
            assert r.returncode == 2 and "usage" in r.stderr, (args, r)

        # A project with no hub running: the hub of every kiri started (not
        # under the kiri kiri-hub runs in), then the project's desk.
        p = run(t, "proj", wait=False, env={"KIRI_SOCKET": kiri})
        try:
            assert opened(t) == DESK
            s = starts(t)[-1]
            assert s["KIRI_HUB_SOCKET"].endswith("/hub.sock") and s["KIRI_SOCKET"] is None and s["KIRI_HUB_ONCE"] is None, s
        finally:
            os.killpg(p.pid, 15)
            p.wait(timeout=10)

        # What is missing is said, and nothing started.
        other = {"KIRI_SOCKET": kiri + "2"}
        r = run(t, env={**other, "PATH": "/usr/bin:/bin"})
        assert r.returncode == 1 and "mix (Elixir) is not found" in r.stderr, r
        r = run(t, env={**other, "KIRI_HUB_HOME": os.path.join(t["dir"], "nowhere")})
        assert r.returncode == 1 and "KIRI_HUB_HOME" in r.stderr, r
        shutil.rmtree(os.path.join(t["hub"], "deps"))
        r = run(t, env=other)
        assert r.returncode == 1 and "mix setup" in r.stderr, r
        r = run(t, "--bad")
        assert r.returncode == 2 and "usage" in r.stderr, r
        print("kiri-hub: ok")
    finally:
        kill_hubs(t)
        shutil.rmtree(t["dir"], ignore_errors=True)


if __name__ == "__main__":
    main()

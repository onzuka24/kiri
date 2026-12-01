"""Tests of kiri-hub (#182, src/bin/kiri-hub.rs) with a fake `mix` and a fake
opener: no Elixir is needed. The hub it starts is the fake one, in a
temporary hub/ (with mix.exs and deps/) given as KIRI_HUB_HOME.

    cargo build --release && python3 tools/kiri_hub_test.py target/release/kiri-hub
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

# A fake `mix phx.server`: the hub's tools' socket answering `url`, writing
# its environment and where it was started.
FAKE_MIX = r'''#!/usr/bin/env python3
import json, os, socket, sys
assert sys.argv[1:] == ["phx.server"], sys.argv
d = os.environ["FAKE_DIR"]
with open(os.path.join(d, "starts"), "a") as f:
    f.write(json.dumps({k: os.environ.get(k) for k in ("KIRI_HUB_SOCKET", "KIRI_HUB_PORT", "KIRI_HUB_ONCE", "KIRI_HUB_DIR", "KIRI_HUB_PTY")} | {"cwd": os.getcwd()}) + "\n")
print("fake hub log", flush=True)
s = socket.socket(socket.AF_UNIX)
s.bind(os.environ["KIRI_HUB_SOCKET"])
s.listen()
while True:
    c, _ = s.accept()
    if json.loads(c.makefile().readline())["method"] == "url":
        c.sendall(b'{"id": 1, "result": {"url": "http://127.0.0.1:5555/?t=k"}}\n')
    c.close()
'''

URL = "http://127.0.0.1:5555/?t=k"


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
    def frames(p):
        out = b""
        while len(head := p.stdout.read(4)) == 4:
            out += p.stdout.read(int.from_bytes(head, "big"))
        return out

    def send(p, data):
        p.stdin.write(len(data).to_bytes(4, "big") + data)
        p.stdin.flush()

    p = subprocess.Popen([binary, "pty", "--cols", "100", "--rows", "30", "--", "/bin/sh", "-c",
                          "stty size; read x; stty size; echo got $x; exit 3"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    time.sleep(0.5)
    send(p, b"\x01" + (120).to_bytes(2, "big") + (40).to_bytes(2, "big"))
    time.sleep(0.1)
    send(p, b"\x00hello\r")
    out = frames(p)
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


def main():
    pty(sys.argv[1] if len(sys.argv) > 1 else "target/release/kiri-hub")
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

        # Without KIRI_SOCKET, in the foreground: the default socket and
        # port; the hub's log in this terminal, the window opened once it
        # answers, and kiri-hub waits for the hub.
        p = run(t, wait=False)
        try:
            assert opened(t) == URL
            s = starts(t)[-1]
            assert s["KIRI_HUB_SOCKET"] == os.path.join(t["tmp"], "kiri", "hub.sock") and s["KIRI_HUB_PORT"] is None and s["KIRI_HUB_ONCE"] is None, s
            assert p.poll() is None, "kiri-hub waits for the hub in the foreground"
        finally:
            os.killpg(p.pid, 15)
            p.wait()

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

"""Tests of hub/bin/kiri-hub (#182) with a fake `mix` and a fake opener:
no Elixir is needed. The launcher is copied into a temporary hub/ (with a
deps/ directory), so that the hub it starts is the fake one.

    python3 hub/bin/kiri_hub_test.py
"""

import hashlib
import os
import shutil
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))

# A fake `mix phx.server`: the hub's tools' socket answering `url`, writing
# its environment and how many times it was started.
FAKE_MIX = r'''#!/usr/bin/env python3
import json, os, socket, sys
assert sys.argv[1:] == ["phx.server"], sys.argv
d = os.environ["FAKE_DIR"]
with open(os.path.join(d, "starts"), "a") as f:
    f.write(json.dumps({k: os.environ.get(k) for k in ("KIRI_HUB_SOCKET", "KIRI_HUB_PORT", "KIRI_HUB_ONCE", "KIRI_HUB_DIR")} | {"cwd": os.getcwd()}) + "\n")
print("fake hub log", flush=True)
path = os.environ["KIRI_HUB_SOCKET"]
s = socket.socket(socket.AF_UNIX)
s.bind(path)
s.listen()
while True:
    c, _ = s.accept()
    line = c.makefile().readline()
    if json.loads(line)["method"] == "url":
        c.sendall(b'{"id": 1, "result": {"url": "http://127.0.0.1:5555/?t=k"}}\n')
    c.close()
'''


def run(t, *args, env=None, wait=True):
    e = dict(os.environ, PATH=t["path"], TMPDIR=t["tmp"], FAKE_DIR=t["dir"], KIRI_HUB_OPENER=f"sh {t['opener']}")
    for k in ("KIRI_SOCKET", "KIRI_HUB_SOCKET", "KIRI_HUB_PORT", "SSH_CONNECTION"):
        e.pop(k, None)
    e.update(env or {})
    cmd = [sys.executable, t["launcher"], *args]
    if not wait:
        return subprocess.Popen(cmd, env=e, cwd=t["dir"], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)
    return subprocess.run(cmd, env=e, cwd=t["dir"], capture_output=True, text=True, timeout=30)


def starts(t):
    import json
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


def setup():
    d = tempfile.mkdtemp(prefix="kh")
    hub = os.path.join(d, "hub")
    os.makedirs(os.path.join(hub, "bin"))
    os.makedirs(os.path.join(hub, "deps"))
    launcher = os.path.join(hub, "bin", "kiri-hub")
    shutil.copy(os.path.join(HERE, "kiri-hub"), launcher)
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
    path = f"{bindir}:/usr/bin:/bin"
    return {"dir": d, "hub": hub, "launcher": launcher, "opener": opener, "tmp": tmp, "path": path}


def main():
    t = setup()
    try:
        url = "http://127.0.0.1:5555/?t=k"
        kiri = os.path.join(t["dir"], "kiri.sock")
        h = hashlib.sha1(os.path.realpath(kiri).encode()).hexdigest()[:10]
        own = os.path.join(t["tmp"], "kiri", f"hub-{h}.sock")

        # Under a kiri, in the background: a hub of its own (a port the
        # system chooses, ending with that kiri), its log next to its socket.
        r = run(t, "--background", env={"KIRI_SOCKET": kiri})
        assert r.returncode == 0, r.stderr
        assert url in r.stdout, r.stdout
        assert opened(t) == url
        [s] = starts(t)
        assert s["KIRI_HUB_SOCKET"] == own and s["KIRI_HUB_PORT"] == "0" and s["KIRI_HUB_ONCE"] == "1", s
        assert os.path.realpath(s["cwd"]) == os.path.realpath(t["hub"]) and os.path.realpath(s["KIRI_HUB_DIR"]) == os.path.realpath(t["dir"]), s
        with open(own[:-5] + ".log") as f:
            assert "fake hub log" in f.read()

        # Again: the hub running is used, not started again.
        r = run(t, env={"KIRI_SOCKET": kiri})
        assert r.returncode == 0 and url in r.stdout, r
        assert opened(t) == url
        assert len(starts(t)) == 1
        # --no-open, and over ssh: the URL only.
        for extra in ({}, {"SSH_CONNECTION": "1 2 3 4"}):
            args = ["--no-open"] if not extra else []
            r = run(t, *args, env={"KIRI_SOCKET": kiri, **extra})
            assert url in r.stdout and not os.path.exists(os.path.join(t["dir"], "opened")), r

        # Without KIRI_SOCKET, in the foreground: the default socket and
        # port; the hub takes the process, and the window opens once it
        # answers.
        p = run(t, wait=False)
        try:
            assert opened(t) == url
            s = starts(t)[-1]
            assert s["KIRI_HUB_SOCKET"] == os.path.join(t["tmp"], "kiri", "hub.sock") and s["KIRI_HUB_PORT"] is None and s["KIRI_HUB_ONCE"] is None, s
            assert p.poll() is None, "the hub runs in the foreground"
        finally:
            os.killpg(p.pid, 15)
            p.wait()

        # No mix, no deps: said, nothing started.
        r = run(t, env={"KIRI_SOCKET": kiri + "2", "PATH": "/usr/bin:/bin"})
        assert r.returncode == 1 and "mix (Elixir) is not found" in r.stderr, r
        shutil.rmtree(os.path.join(t["hub"], "deps"))
        r = run(t, env={"KIRI_SOCKET": kiri + "2"})
        assert r.returncode == 1 and "mix setup" in r.stderr, r
        print("kiri-hub: ok")
    finally:
        kill_hubs(t)
        shutil.rmtree(t["dir"], ignore_errors=True)


if __name__ == "__main__":
    main()

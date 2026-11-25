"""Tests for tools/kiri_ghost.py, the ghosts (#102).

usage: python3 tools/kiri_ghost_test.py target/release/kiri
Makes a git repository in a temporary directory, starts kiri there with a
screen (a PTY) and `--listen`, and two ghosts on it:

- `check`, with a small checker (check.py, which finds the lines with
  BROKEN) for `--cmd`: it finds what is broken in unsaved buffers, in
  uncommitted and untracked files, the list empties when all is fixed, it
  follows a commit, and it writes nothing to the working tree nor to
  target/; the worktree is gone when kiri ends.
- `watch`: two agents at one file, an agent quiet in the deep fog, a fog
  left with nobody in it.

Exits 1 if a check fails. A few seconds.
"""
import json, os, pty, select, shutil, socket, subprocess, sys, tempfile, threading, time

KIRI = os.path.abspath(shutil.which(sys.argv[1]) or sys.argv[1])
GHOST = os.path.join(os.path.dirname(os.path.abspath(__file__)), "kiri_ghost.py")
failures = []


def check(what, got, want):
    if got != want:
        failures.append(what)
        print(f"FAIL {what}\n   got:  {got!r}\n   want: {want!r}")


class Agent:
    """A plain RPC client on the session's socket."""
    def __init__(self, name, role="agent"):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect("k.sock")
        self.r, self.w = self.s.makefile("r", encoding="utf-8"), self.s.makefile("w", encoding="utf-8")
        self.n = 0
        self.call("hello", name=name, role=role)

    def call(self, method, **params):
        self.n += 1
        self.w.write(json.dumps({"id": self.n, "method": method, "params": params}) + "\n")
        self.w.flush()
        while True:
            msg = json.loads(self.r.readline())
            if msg.get("id") == self.n:
                if "error" in msg:
                    raise RuntimeError(msg["error"]["message"])
                return msg["result"]


class Ghost:
    """A ghost's process; its output is read on a thread."""
    def __init__(self, *args):
        self.p = subprocess.Popen([sys.executable, GHOST, *args, "--socket", "k.sock"], stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT, text=True)
        self.out = []
        threading.Thread(target=lambda: [self.out.append(x) for x in self.p.stdout], daemon=True).start()


def report(obs, name, pred, timeout=8):
    """The report of ghost `name` once `pred` holds for it (else the last)."""
    end, items = time.time() + timeout, None
    while time.time() < end:
        rows = [a for a in obs.call("agents")["agents"] if a.get("role") == "ghost" and a.get("name") == name]
        if rows:
            items = rows[0].get("report")
            if pred(items):
                return items
        time.sleep(0.05)
    return items


def where(items):
    return sorted((i["path"], i["line"], i["col"]) for i in items or [])


def git(*args):
    return subprocess.run(["git", *args], capture_output=True, text=True, check=True).stdout


work = os.path.realpath(tempfile.mkdtemp(prefix="kghost-"))   # the socket is named relative to it
os.chdir(work)
os.environ["XDG_STATE_HOME"] = os.path.join(work, "state")
open(".gitignore", "w").write("k.sock\nstate/\n")
open("check.py", "w").write(f"""import os, sys
t = os.environ.get("CARGO_TARGET_DIR", "")
if not t or os.path.realpath(t).startswith({work!r} + os.sep):
    print("check.py:1:1: error: CARGO_TARGET_DIR is " + repr(t))
bad = 0
for name in sorted(os.listdir(".")):
    if name.endswith(".txt"):
        for i, line in enumerate(open(name), 1):
            if "BROKEN" in line:
                print(f"{{name}}:{{i}}:{{line.index('BROKEN') + 1}}: error: a broken line")
                bad += 1
print("checked")
sys.exit(1 if bad else 0)
""")
open("a.txt", "w").write("fine\n")
open("b.txt", "w").write("fine\n")
git("init", "-q")
git("add", ".")
git("-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "start")
# Not committed: a change on disk, and an untracked file.
open("b.txt", "w").write("fine\nfine\nBROKEN on disk\n")
open("u.txt", "w").write("  BROKEN untracked\n")
before = {f: open(f).read() for f in ("a.txt", "b.txt", "u.txt", "check.py")}
status = git("status", "--porcelain")

pid, fd = pty.fork()
if pid == 0:
    os.environ["TERM"] = "xterm"; os.execv(KIRI, [KIRI, "--clean", "--listen", "k.sock", "a.txt"])
def reader():   # a terminal always reads what is drawn
    while True:
        try:
            if select.select([fd], [], [], 0.1)[0] and not os.read(fd, 65536): return
        except OSError: return
threading.Thread(target=reader, daemon=True).start()
for _ in range(100):
    if os.path.exists("k.sock"): break
    time.sleep(0.05)
obs = Agent("observer", "viewer")
alice = Agent("alice")

# ---- check: what is on disk and not committed ------------------------------
ghost = Ghost("check", "--quiet", "0.3", "--cmd", f"{sys.executable} check.py")
got = report(obs, "check", lambda r: r is not None and len(r) == 2)
check("check: the uncommitted and the untracked file", where(got), [("b.txt", 3, 1), ("u.txt", 1, 3)])
check("check: the item", got and got[0], {"path": "b.txt", "line": 3, "col": 1, "severity": "error", "text": "a broken line"})
check("a ghost is not an agent", sum(a["role"] == "agent" for a in obs.call("agents")["agents"]), 1)

# ---- check: an unsaved buffer ----------------------------------------------
alice.call("set_lines", path="a.txt", start=0, end=1, lines=["fine", "BROKEN in kiri"])
got = report(obs, "check", lambda r: any(i["path"] == "a.txt" for i in r or []))
check("check: the unsaved buffer", where(got), [("a.txt", 2, 1), ("b.txt", 3, 1), ("u.txt", 1, 3)])
check("check: the file on disk is as it was", open("a.txt").read(), "fine\n")

# ---- check: all fixed in kiri, unsaved: the list empties --------------------
alice.call("set_lines", path="a.txt", start=0, end=2, lines=["fine"])
alice.call("set_lines", path="b.txt", start=2, end=3, lines=["fixed"])
alice.call("set_lines", path="u.txt", start=0, end=1, lines=["fixed"])
check("check: fixed, nothing to report", report(obs, "check", lambda r: r == []), [])
check("check: the working tree is untouched", ({f: open(f).read() for f in before}, git("status", "--porcelain")), (before, status))
check("check: nothing in target/", os.path.exists("target"), False)

# ---- check: a commit moves HEAD; b.txt in kiri still counts -----------------
git("-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qam", "b")
alice.call("set_lines", path="a.txt", start=0, end=1, lines=["BROKEN again"])
got = report(obs, "check", lambda r: any(i["path"] == "a.txt" for i in r or []))
check("check: after a commit", where(got), [("a.txt", 1, 1)])

# ---- a ghost cannot write ----------------------------------------------------
g = Agent("intruder", "ghost")
try:
    g.call("set_lines", path="a.txt", start=0, end=1, lines=["x"])
    check("a ghost's write", "went in", "refused")
except RuntimeError as e:
    check("a ghost's write", str(e), "a ghost only reads: set_lines is refused")
g.s.shutdown(socket.SHUT_RDWR)   # close() alone leaves the files of makefile open

# ---- watch -------------------------------------------------------------------
watch = Ghost("watch", "--idle", "0.5", "--every", "0.2")
bob = Agent("bob")
bob.call("get_lines", path="a.txt", start=0, end=1)
alice.call("get_lines", path="a.txt", start=0, end=1)
got = report(obs, "watch", lambda r: any(i["text"].startswith("2 agents") for i in r or []))
check("watch: two agents at one file", [(i["path"], i["text"]) for i in got or [] if i["path"] == "a.txt"],
      [("a.txt", "2 agents at this file now: alice, bob")])
bob.call("fog", join=True)
got = report(obs, "watch", lambda r: any(i["text"].startswith("bob has been quiet") for i in r or []))
check("watch: quiet in the deep fog", any(i["text"].startswith("bob has been quiet") for i in got or []), True)
bob.s.shutdown(socket.SHUT_RDWR)
got = report(obs, "watch", lambda r: any("nobody" in i["text"] for i in r or []))
check("watch: a fog left with nobody", any("nobody in it" in i["text"] for i in got or []), True)

# ---- the session ends: the ghosts go, and the worktree with them -------------
try:
    alice.call("quit", force=True)
except ValueError:
    pass   # gone before it answered
for name, p in (("check", ghost), ("watch", watch)):
    try:
        p.p.wait(timeout=5)
    except subprocess.TimeoutExpired:
        check(f"{name}: ends with the session", "still running", "ended")
        p.p.kill()
time.sleep(0.1)
tree = next((x.split(" at ", 1)[1].strip() for x in ghost.out if " a worktree of its own at " in x), None)
check("check: said where its worktree was", tree is not None, True)
check("check: its worktree is gone", tree and os.path.exists(tree), False)
check("check: git knows one worktree", git("worktree", "list").count("\n"), 1)
check("check: its output is shown", any(x.strip() == "checked" for x in ghost.out), True)
try:
    os.waitpid(pid, 0)
except ChildProcessError:
    pass
os.chdir("/")
shutil.rmtree(work, ignore_errors=True)
if failures:
    print("".join(ghost.out[-40:]))
    print(f"{len(failures)} failed")
    sys.exit(1)
print("ok")

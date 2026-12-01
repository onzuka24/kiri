"""Tests for tools/kiri_lookout.py, the lookouts (#102).

usage: python3 tools/kiri_lookout_test.py target/release/kiri
Makes a git repository in a temporary directory, starts kiri there with a
screen (a PTY) and `--listen`, and two lookouts on it:

- `check`, with a small checker (check.py, which finds the lines with
  BROKEN) for `--cmd`: it finds what is broken in unsaved buffers, in
  uncommitted and untracked files, the list empties when all is fixed, it
  follows a commit, and it writes nothing to the working tree nor to
  target/; the worktree is gone when kiri ends.
- `watch`: two agents at one file, an agent quiet in the deep fog, a fog
  left with nobody in it.
- `review`, with a stand-in for `claude` (it notes how it was run, and
  finds a problem when the change adds a STALE line): it does not look
  while the check fails nor for a change smaller than `--min-lines`, it
  runs in its worktree with only the reading tools and without the
  session's KIRI_SOCKET, its prompt has what the project's
  .kiri/lookout.md asks (#188), a problem goes when its file changes, and
  the budget caps one look and then stops the looks.

Exits 1 if a check fails. A few seconds.
"""
import json, os, pty, select, shutil, socket, subprocess, sys, tempfile, threading, time

KIRI = os.path.abspath(shutil.which(sys.argv[1]) or sys.argv[1])
LOOKOUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "kiri_lookout.py")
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


class Lookout:
    """A lookout's process; its output is read on a thread."""
    def __init__(self, *args):
        self.p = subprocess.Popen([sys.executable, LOOKOUT, *args, "--socket", "k.sock"], stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT, text=True)
        self.out = []
        threading.Thread(target=lambda: [self.out.append(x) for x in self.p.stdout], daemon=True).start()


def report(obs, name, pred, timeout=8):
    """The report of lookout `name` once `pred` holds for it (else the last)."""
    end, items = time.time() + timeout, None
    while time.time() < end:
        rows = [a for a in obs.call("agents")["agents"] if a.get("role") == "lookout" and a.get("name") == name]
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


work = os.path.realpath(tempfile.mkdtemp(prefix="klookout-"))   # the socket is named relative to it
os.chdir(work)
os.environ["XDG_STATE_HOME"] = os.path.join(work, "state")
os.environ.pop("KIRI_SOCKET", None)   # given by a kiri this runs under (#108): not ours
open(".gitignore", "w").write("k.sock\nstate/\n.kiri/\n")
# What this project asks its lookouts for besides (#188); ignored, as most projects ignore .kiri/.
os.makedirs(".kiri")
open(".kiri/lookout.md", "w").write("Look at the pairs of a.txt and b.txt.\n")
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
lookout = Lookout("check", "--quiet", "0.3", "--cmd", f"{sys.executable} check.py")
got = report(obs, "check", lambda r: r is not None and len(r) == 2)
check("check: the uncommitted and the untracked file", where(got), [("b.txt", 3, 1), ("u.txt", 1, 3)])
check("check: the item", got and got[0], {"path": "b.txt", "line": 3, "col": 1, "severity": "error", "text": "a broken line"})
check("a lookout is not an agent", sum(a["role"] == "agent" for a in obs.call("agents")["agents"]), 1)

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

# ---- a lookout cannot write --------------------------------------------------
g = Agent("intruder", "lookout")
try:
    g.call("set_lines", path="a.txt", start=0, end=1, lines=["x"])
    check("a lookout's write", "went in", "refused")
except RuntimeError as e:
    check("a lookout's write", str(e), "a lookout only reads: set_lines is refused")
g.s.shutdown(socket.SHUT_RDWR)   # close() alone leaves the files of makefile open

# ---- watch -------------------------------------------------------------------
watch = Lookout("watch", "--idle", "0.5", "--every", "0.2")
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

# ---- review: Claude Code looks once the check passes -------------------------
aside = tempfile.mkdtemp(prefix="klookout-claude-")   # out of the repository: not part of the change
fake, calls = os.path.join(aside, "claude"), os.path.join(aside, "calls")
open(fake, "w").write(f"""#!{sys.executable}
import json, os, sys
prompt = sys.stdin.read()
stale = "\\n+STALE" in prompt
with open({calls!r}, "a") as f:
    f.write(json.dumps({{"args": sys.argv[1:], "cwd": os.getcwd(), "socket": "KIRI_SOCKET" in os.environ, "stale": stale,
                        "project": "Look at the pairs of a.txt and b.txt." in prompt}}) + "\\n")
items = [{{"path": "a.txt", "line": 2, "severity": "warning", "text": "the doc is stale"}}] if stale else []
print(json.dumps({{"type": "result", "subtype": "success", "is_error": False, "total_cost_usd": 0.4,
                  "structured_output": {{"items": items}}}}))
""")
os.chmod(fake, 0o755)


def looks():
    return [json.loads(x) for x in open(calls)] if os.path.exists(calls) else []


def until(pred, timeout=8):
    end = time.time() + timeout
    while time.time() < end and not pred():
        time.sleep(0.05)
    return pred()


os.environ["KIRI_SOCKET"] = os.path.join(work, "k.sock")   # as a lookout in a Ghostty cell has it
review = Lookout("review", "--quiet", "0.3", "--cmd", f"{sys.executable} check.py", "--claude", fake,
                 "--min-lines", "3", "--max-usd", "0.5", "--budget", "0.6")
del os.environ["KIRI_SOCKET"]
got = report(obs, "review", lambda r: r is not None and len(r) == 1)
check("review: the check fails first", where(got), [("a.txt", 1, 1)])
check("review: no look while it fails", looks(), [])
# a.txt +3 lines, u.txt (untracked, fixed in kiri) +1: one look.
alice.call("set_lines", path="a.txt", start=0, end=1, lines=["fine", "STALE doc", "x1", "x2"])
got = report(obs, "review", lambda r: any(i["text"] == "the doc is stale" for i in r or []))
check("review: what Claude found", got, [{"path": "a.txt", "line": 2, "col": None, "severity": "warning", "text": "the doc is stale"}])
seen = looks()
tree = next((x.split(" at ", 1)[1].strip() for x in review.out if " a worktree of its own at " in x), "")
check("review: one look", len(seen), 1)
if seen:
    a = seen[0]["args"]
    check("review: in its worktree", os.path.realpath(seen[0]["cwd"]), os.path.realpath(tree))
    check("review: not as the session's", seen[0]["socket"], False)
    check("review: with what .kiri/lookout.md asks", seen[0]["project"], True)
    check("review: only the reading tools", a[a.index("--tools") + 1], "Read,Grep,Glob")
    check("review: the cap of one look", a[a.index("--max-budget-usd") + 1], "0.50")
    check("review: the answer's shape", "--json-schema" in a and "-p" in a, True)
# A change of 2 lines: no look, and the problem in a.txt goes with its text.
alice.call("set_lines", path="a.txt", start=3, end=4, lines=["y2"])
check("review: the problem goes when its file changes", report(obs, "review", lambda r: r == []), [])
time.sleep(0.5)
check("review: no look for a small change", len(looks()), 1)
# 5 lines: a look with what is left of the budget.
alice.call("set_lines", path="a.txt", start=2, end=4, lines=["z1", "z2", "z3"])
until(lambda: len(looks()) == 2)
seen = looks()
check("review: a second look", len(seen), 2)
if len(seen) == 2:
    a = seen[1]["args"]
    check("review: the rest of the budget", a[a.index("--max-budget-usd") + 1], "0.20")
# The budget is spent: no more looks.
alice.call("set_lines", path="a.txt", start=5, end=5, lines=["w1", "w2", "w3"])
check("review: says the budget is spent", until(lambda: any("budget" in x and "spent:" in x for x in review.out)), True)
check("review: no look after the budget", len(looks()), 2)
shutil.rmtree(aside, ignore_errors=True)

# ---- the session ends: the lookouts go, and the worktree with them -----------
try:
    alice.call("quit", force=True)
except ValueError:
    pass   # gone before it answered
for name, p in (("check", lookout), ("watch", watch), ("review", review)):
    try:
        p.p.wait(timeout=5)
    except subprocess.TimeoutExpired:
        check(f"{name}: ends with the session", "still running", "ended")
        p.p.kill()
time.sleep(0.1)
tree = next((x.split(" at ", 1)[1].strip() for x in lookout.out if " a worktree of its own at " in x), None)
check("check: said where its worktree was", tree is not None, True)
check("check: its worktree is gone", tree and os.path.exists(tree), False)
check("check: git knows one worktree", git("worktree", "list").count("\n"), 1)
check("check: its output is shown", any(x.strip() == "checked" for x in lookout.out), True)
try:
    os.waitpid(pid, 0)
except ChildProcessError:
    pass
os.chdir("/")
shutil.rmtree(work, ignore_errors=True)
if failures:
    print("".join(lookout.out[-40:]))
    print(f"{len(failures)} failed")
    sys.exit(1)
print("ok")

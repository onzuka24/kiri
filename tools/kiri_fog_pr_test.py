"""Tests for plugin/kiri_fog_pr.py: the fog's branch and pull request (#123).

usage: python3 tools/kiri_fog_pr_test.py target/release/kiri
A bare repository stands for GitHub's, and a stand-in `gh` on PATH records
what it is asked. The fog runs on a real `kiri --embed` through the bridge,
as a team's leader would run it. Exits 1 if a check fails.
"""
import json, os, shutil, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
KIRI = os.path.abspath(shutil.which(sys.argv[1]) or sys.argv[1])
SCRIPT = os.path.join(ROOT, "plugin", "kiri_fog_pr.py")
BRIDGE = os.path.join(ROOT, "plugin", "kiri_mcp.py")
failures = []


def check(what, got, want):
    if got != want:
        failures.append(what)
        print(f"FAIL {what}\n   got:  {got!r}\n   want: {want!r}")


def sh(*args, cwd=None):
    return subprocess.run(args, cwd=cwd, capture_output=True, text=True)


class Client:
    """An MCP client over the stdio of one bridge process."""
    def __init__(self, *args):
        self.p = subprocess.Popen([sys.executable, BRIDGE, *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.n = 0

    def send(self, method, params=None):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params or {}}) + "\n")
        self.p.stdin.flush()
        return json.loads(self.p.stdout.readline())

    def tool(self, name, **args):
        r = self.send("tools/call", {"name": name, "arguments": args})["result"]
        return r["content"][0]["text"], r["isError"]

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=5)


def fog_pr(*args):
    return sh(sys.executable, SCRIPT, *args)


work = os.path.realpath(tempfile.mkdtemp(prefix="kfogpr-"))   # git names it so
os.environ["XDG_STATE_HOME"] = os.path.join(work, "state")
os.environ.pop("KIRI_SOCKET", None)
for k, v in {"GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.com", "GIT_COMMITTER_NAME": "t",
             "GIT_COMMITTER_EMAIL": "t@example.com", "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}.items():
    os.environ[k] = v
# The stand-in for gh: `pr create` answers a URL; every call is logged, with
# the body file's text.
bin_dir = os.path.join(work, "bin")
os.mkdir(bin_dir)
GH_LOG = os.path.join(work, "gh.log")
with open(os.path.join(bin_dir, "gh"), "w") as f:
    f.write(f"""#!{sys.executable}
import json, sys
args = sys.argv[1:]
body = open(args[args.index("--body-file") + 1]).read() if "--body-file" in args else None
with open({GH_LOG!r}, "a") as f:
    f.write(json.dumps({{"args": args, "body": body}}) + "\\n")
if args[:2] == ["pr", "create"]:
    print("https://github.com/example/repo/pull/7")
""")
os.chmod(os.path.join(bin_dir, "gh"), 0o755)
os.environ["PATH"] = bin_dir + os.pathsep + os.environ["PATH"]


def gh_calls():
    try:
        return [json.loads(l) for l in open(GH_LOG)]
    except FileNotFoundError:
        return []


remote = os.path.join(work, "remote.git")
sh("git", "init", "-q", "--bare", "-b", "main", remote)
repo = os.path.join(work, "repo")
sh("git", "clone", "-q", remote, repo)
os.chdir(repo)
open("a.py", "w").write("one = 1\ntwo = 2\nthree = 3\n")
open("b.py", "w").write("x = 1\n")
sh("git", "add", ".")
sh("git", "commit", "-q", "-m", "first")
sh("git", "push", "-q", "origin", "main")
sh("git", "remote", "set-head", "origin", "main")
base = sh("git", "rev-parse", "HEAD").stdout.strip()
# The person is on another branch, with a change of their own that is not
# part of the fog, in a file the fog changes too.
sh("git", "switch", "-q", "-c", "theirs")
open("a.py", "w").write("# theirs\none = 1\ntwo = 2\nthree = 3\n")

r = fog_pr("show")
check("no pull request at first", (r.returncode, "no fog pull request" in r.stderr), (1, True))

# ---- without a pull request, `enter` tells how to open one -----------------
c = Client("--embed", KIRI)
c.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
text = c.tool("kiri_fog", action="enter")[0]
check("enter with no pull request tells how to open one", ("kiri_fog_pr.py start --title" in text, "This fog has" in text), (True, False))
c.tool("kiri_fog", action="clear")
c.close()

# ---- start: the branch on the remote and a draft pull request ---------------
r = fog_pr("start", "--title", "Fog work", "--branch", "fog/t")
check("start", (r.returncode, r.stderr), (0, ""))
draft = os.path.join(repo, ".git", "kiri", "pr", "fog%t.md")
check("start says the draft", f"draft: {draft}" in r.stdout, True)
check("the checkout is not changed", (sh("git", "branch", "--show-current").stdout.strip(), open("a.py").read().startswith("# theirs")), ("theirs", True))
tip = sh("git", "ls-remote", remote, "refs/heads/fog/t").stdout.split()[0]
check("the branch is an empty commit on the base", (sh("git", "rev-parse", f"{tip}^").stdout.strip(),
      sh("git", "rev-parse", f"{tip}^{{tree}}").stdout.strip() == sh("git", "rev-parse", f"{base}^{{tree}}").stdout.strip()), (base, True))
create = gh_calls()[-1]["args"]
check("a draft pull request", (create[:3], create[create.index("--base") + 1], create[create.index("--head") + 1]), (["pr", "create", "--draft"], "main", "fog/t"))
check("show", fog_pr("show").stdout.splitlines()[1], "pull request: https://github.com/example/repo/pull/7")
r = fog_pr("start", "--title", "again")
check("only one at a time", (r.returncode, "has a fog pull request already" in r.stderr), (1, True))

# ---- the fog: members write their part in the draft through kiri -----------
c = Client("--embed", KIRI)
c.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
text = c.tool("kiri_fog", action="enter")[0]
check("enter with a pull request tells where to write", (f"This fog has a draft pull request, https://github.com/example/repo/pull/7: before leaving, write your part in {draft}" in text, "start --title" in text), (True, False))
c.tool("kiri_replace", path="a.py", old_text="two = 2", new_text="two = 20", save=True)
c.tool("kiri_write", path="c.py", content="new = 1\n", save=True)
c.tool("kiri_read", path=draft)
c.tool("kiri_replace", path=draft, old_text="<!-- parts end", new_text="### alice\n\nTwenty.\n\n<!-- parts end", save=True)
c.tool("kiri_replace", path=draft, old_text="<!-- parts end", new_text="### bob\n\nA new file.\n\n<!-- parts end", save=True)
r = fog_pr("note")
check("note puts the draft on the pull request", (r.returncode, "### alice\n\nTwenty.\n\n### bob" in (gh_calls()[-1]["body"] or "")), (0, True))
text, err = c.tool("kiri_fog", action="clear")
saved = text.split("The diff is also in ")[1].split(" ")[0]
check("clear saves the diff and tells how to finish", (os.path.isfile(saved), f"finish --diff {saved}" in text, err), (True, True, False))
check("the draft is in the fog's diff too", "+++ b/.git/kiri/pr/fog%t.md" in open(saved).read(), True)
c.close()

# ---- finish: the fog's diff as one commit on the branch ---------------------
r = fog_pr("finish", "--diff", saved, "-m", "Fog work\n\nTwo changes.")
check("finish", (r.returncode, r.stderr), (0, ""))
check("finish says it took less context (the person's line was next to the fog's)", "with less context" in r.stdout, True)
check("finish says what it left out", "Left out (not files of the working tree): .git/kiri/pr/fog%t.md." in r.stdout, True)
tip = sh("git", "ls-remote", remote, "refs/heads/fog/t").stdout.split()[0]
check("one commit on the base, in place of the empty one", sh("git", "rev-parse", f"{tip}^").stdout.strip(), base)
check("the message", sh("git", "log", "-1", "--format=%B", tip).stdout.strip(), "Fog work\n\nTwo changes.")
check("the files: the fog's changes only", sh("git", "diff", "--name-status", base, tip).stdout.split("\n")[:2], ["M\ta.py", "A\tc.py"])
check("the person's change before the fog is not in it", sh("git", "show", f"{tip}:a.py").stdout, "one = 1\ntwo = 20\nthree = 3\n")
check("the description goes up again", "### bob" in (gh_calls()[-1]["body"] or ""), True)
check("the pull request is forgotten", fog_pr("show").returncode, 1)
check("the working tree is as it was", (sh("git", "branch", "--show-current").stdout.strip(), sh("git", "status", "--short").stdout.split("\n")[:2]), ("theirs", [" M a.py", "?? c.py"]))

# ---- someone pushed to the branch: build on it ------------------------------
r = fog_pr("start", "--title", "Second", "--branch", "fog/u")
other = os.path.join(work, "other")
sh("git", "clone", "-q", "-b", "fog/u", remote, other)
open(os.path.join(other, "b.py"), "w").write("x = 2\n")
sh("git", "commit", "-q", "-am", "theirs on the branch", cwd=other)
sh("git", "push", "-q", "origin", "fog/u", cwd=other)
pushed = sh("git", "rev-parse", "HEAD", cwd=other).stdout.strip()
diff = "--- a/a.py\n+++ b/a.py\n@@ -1,3 +1,3 @@\n one = 1\n-two = 2\n+two = 22\n three = 3\n"
r = subprocess.run([sys.executable, SCRIPT, "finish", "--diff", "-"], input=diff, capture_output=True, text=True)
check("finish on a branch someone pushed to", (r.returncode, r.stderr), (0, ""))
tip = sh("git", "ls-remote", remote, "refs/heads/fog/u").stdout.split()[0]
check("it builds on what they pushed", (sh("git", "rev-parse", f"{tip}^").stdout.strip(), sh("git", "log", "-1", "--format=%s", tip).stdout.strip()), (pushed, "Second"))

# ---- two diffs: the fixes after the fog cleared, in a fog of their own ------
fog_pr("start", "--title", "Fourth", "--branch", "fog/w")
first = os.path.join(work, "first.diff")
open(first, "w").write("--- a/b.py\n+++ b/b.py\n@@ -1 +1 @@\n-x = 1\n+x = 3\n--- a/d.py\n+++ b/d.py\n@@ -0,0 +1 @@\n+d = 1\n")
open("d.py", "w").write("d = 2\n")
later = "--- a/b.py\n+++ b/b.py\n@@ -1 +1 @@\n-x = 3\n+x = 4\n--- a/d.py\n+++ b/d.py\n@@ -1 +1 @@\n-d = 1\n+d = 2\n"
r = subprocess.run([sys.executable, SCRIPT, "finish", "--diff", first, "--diff", "-"], input=later, capture_output=True, text=True)
check("finish with two diffs", (r.returncode, r.stderr), (0, ""))
tip = sh("git", "ls-remote", remote, "refs/heads/fog/w").stdout.split()[0]
check("the second goes on after the first", (sh("git", "show", f"{tip}:b.py").stdout, sh("git", "show", f"{tip}:d.py").stdout), ("x = 4\n", "d = 2\n"))
os.remove("d.py")

# ---- a diff that does not go on: nothing is pushed --------------------------
fog_pr("start", "--title", "Third", "--branch", "fog/v")
before = sh("git", "ls-remote", remote, "refs/heads/fog/v").stdout.split()[0]
bad = "--- a/a.py\n+++ b/a.py\n@@ -1,2 +1,2 @@\n-nothing = 0\n+something = 1\n zero = 0\n"
r = subprocess.run([sys.executable, SCRIPT, "finish", "--diff", "-"], input=bad, capture_output=True, text=True)
check("a diff that does not go on", (r.returncode, "does not go onto the branch" in r.stderr), (1, True))
check("nothing was pushed", sh("git", "ls-remote", remote, "refs/heads/fog/v").stdout.split()[0], before)
check("and the pull request is still the fog's", fog_pr("show").returncode, 0)
check("drop", (fog_pr("drop").returncode, fog_pr("show").returncode), (0, 1))

# ---- splitting a diff: a removed line that starts with "--" ---------------
sys.path.insert(0, os.path.join(ROOT, "plugin"))
from kiri_fog_pr import files_of  # noqa: E402
two = "--- a/x.sql\n+++ b/x.sql\n@@ -1,2 +0,0 @@\n--- comment\n-++ two\n--- a/y\n+++ b/y\n@@ -0,0 +1 @@\n+y\n"
check("a removed `-- ` line is not the next file", [(o, n, len(h)) for o, n, h in files_of(two)], [("a/x.sql", "b/x.sql", 3), ("a/y", "b/y", 2)])

shutil.rmtree(work, ignore_errors=True)
print(f"{len(failures)} failure(s)" if failures else "all passed")
sys.exit(1 if failures else 0)

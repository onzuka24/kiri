"""Tests for plugin/kiri_fog_pr.py: the fog's branch and pull request (#123, #145).

usage: python3 tools/kiri_fog_pr_test.py target/release/kiri
A bare repository stands for GitHub's, and a stand-in `gh` on PATH records
what it is asked. The fog runs on a real `kiri --embed` through the bridge,
as a team's leader would run it. Exits 1 if a check fails.
"""
import json, os, shutil, subprocess, sys, tempfile, time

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
GH_PRS = GH_LOG + ".prs"   # branch -> [url, state]
with open(os.path.join(bin_dir, "gh"), "w") as f:
    f.write(f"""#!{sys.executable}
import json, os, sys
args = sys.argv[1:]
body = open(args[args.index("--body-file") + 1]).read() if "--body-file" in args else None
with open({GH_LOG!r}, "a") as f:
    f.write(json.dumps({{"args": args, "body": body}}) + "\\n")
have = json.load(open({GH_PRS!r})) if os.path.exists({GH_PRS!r}) else {{}}
if args[:2] == ["pr", "view"]:
    if args[2] not in have:
        sys.exit(1)
    print(json.dumps({{"url": have[args[2]][0], "state": have[args[2]][1]}}))
if args[:2] == ["pr", "create"]:
    url = "https://github.com/example/repo/pull/%d" % (7 + len(have))
    have[args[args.index("--head") + 1]] = [url, "OPEN"]
    json.dump(have, open({GH_PRS!r}, "w"))
    print(url)
""")
os.chmod(os.path.join(bin_dir, "gh"), 0o755)
os.environ["PATH"] = bin_dir + os.pathsep + os.environ["PATH"]


def pr_state(branch, state, url=None):
    have = json.load(open(GH_PRS)) if os.path.exists(GH_PRS) else {}
    have[branch] = [url or have[branch][0], state]
    json.dump(have, open(GH_PRS, "w"))


def merge(branch):
    """As GitHub merges the branch's pull request (a fast-forward here)."""
    pr_state(branch, "MERGED")
    tip = sh("git", "ls-remote", remote, f"refs/heads/{branch}").stdout.split()[0]
    sh("git", "-C", remote, "update-ref", "refs/heads/main", tip)
    return tip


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
# The person has a change of their own that is not part of the fog, in a
# file the fog changes too.
open("a.py", "w").write("# theirs\none = 1\ntwo = 2\nthree = 3\n")

r = fog_pr("show")
check("no pull request at first", (r.returncode, "no fog pull request" in r.stderr), (1, True))

# ---- without a pull request, `enter` tells how to open one -----------------
c = Client("--embed", KIRI)
c.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
text = c.tool("kiri_fog", action="enter")[0]
check("enter with no pull request tells how to open one", ("kiri_fog_pr.py start`" in text, "This fog has" in text), (True, False))
text = c.tool("kiri_fog")[0]
check("status in a fog with no pull request says so", ("This fog has no draft pull request yet" in text, "kiri_fog_pr.py start`" in text), (True, True))
c.tool("kiri_fog", action="clear")
c.close()

# ---- start: the branch on the remote and a draft pull request ---------------
r = fog_pr("start", "--title", "Fog work", "--branch", "fog/t")
check("start", (r.returncode, r.stderr), (0, ""))
draft = os.path.join(repo, ".git", "kiri", "pr", "fog%t.md")
check("start says the draft", f"draft: {draft}" in r.stdout, True)
tip = sh("git", "ls-remote", remote, "refs/heads/fog/t").stdout.split()[0]
check("the checkout goes onto the new branch, at its empty commit; the files stay", (sh("git", "branch", "--show-current").stdout.strip(),
      sh("git", "rev-parse", "HEAD").stdout.strip() == tip, open("a.py").read().startswith("# theirs"),
      sh("git", "rev-parse", "--abbrev-ref", "@{upstream}").stdout.strip()), ("fog/t", True, True, "origin/fog/t"))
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
check("enter with a pull request tells where to write", (f"This fog has a draft pull request, https://github.com/example/repo/pull/7: before you are done, write your part in {draft}" in text, "start --title" in text), (True, False))
text = c.tool("kiri_fog")[0]
check("status with a pull request tells where to write", (f"write your part in {draft}" in text, "no draft pull request" in text), (True, False))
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
r = fog_pr("finish", "--diff", saved, "-m", "Fog work\n\nTwo changes.", "--title", "Twenty and a new file")
check("finish", (r.returncode, r.stderr), (0, ""))
check("finish gives the pull request its title", gh_calls()[-1]["args"], ["pr", "edit", "https://github.com/example/repo/pull/7", "--title", "Twenty and a new file"])
check("finish says it took less context (the person's line was next to the fog's)", "with less context" in r.stdout, True)
check("finish says what it left out", "Left out (not files of the working tree): .git/kiri/pr/fog%t.md." in r.stdout, True)
tip = sh("git", "ls-remote", remote, "refs/heads/fog/t").stdout.split()[0]
check("one commit on the base, in place of the empty one", sh("git", "rev-parse", f"{tip}^").stdout.strip(), base)
check("the message", sh("git", "log", "-1", "--format=%B", tip).stdout.strip(), "Fog work\n\nTwo changes.")
check("the files: the fog's changes only", sh("git", "diff", "--name-status", base, tip).stdout.split("\n")[:2], ["M\ta.py", "A\tc.py"])
check("the person's change before the fog is not in it", sh("git", "show", f"{tip}:a.py").stdout, "one = 1\ntwo = 20\nthree = 3\n")
check("the description goes up again", "### bob" in (gh_calls()[-2]["body"] or ""), True)
check("the pull request is forgotten", fog_pr("show").returncode, 1)
check("HEAD and the index on the commit: only the person's change is left", (sh("git", "branch", "--show-current").stdout.strip(),
      sh("git", "rev-parse", "HEAD").stdout.strip() == tip, sh("git", "status", "--short").stdout.splitlines()), ("fog/t", True, [" M a.py"]))

# ---- merged: back on main, and the next fog on a new branch -----------------
r = fog_pr("start", "--title", "On", "--branch", "fog/x")
check("while its pull request is open, the work stays on the branch", (r.returncode, "the checkout is on fog/t" in r.stderr), (1, True))
merged = merge("fog/t")

# ---- someone pushed to the branch: build on it ------------------------------
r = fog_pr("start", "--title", "Second", "--branch", "fog/u")
check("start after the merge: back on main first, then a new branch", (r.returncode, "was merged; on main" in r.stdout,
      sh("git", "branch", "--show-current").stdout.strip(), sh("git", "branch", "--list", "fog/t").stdout,
      sh("git", "rev-parse", "HEAD^").stdout.strip()), (0, True, "fog/u", "", merged))
other = os.path.join(work, "other")
sh("git", "clone", "-q", "-b", "fog/u", remote, other)
open(os.path.join(other, "b.py"), "w").write("x = 2\n")
sh("git", "commit", "-q", "-am", "theirs on the branch", cwd=other)
sh("git", "push", "-q", "origin", "fog/u", cwd=other)
pushed = sh("git", "rev-parse", "HEAD", cwd=other).stdout.strip()
diff = "--- a/a.py\n+++ b/a.py\n@@ -1,3 +1,3 @@\n one = 1\n-two = 20\n+two = 22\n three = 3\n"
r = subprocess.run([sys.executable, SCRIPT, "finish", "--diff", "-"], input=diff, capture_output=True, text=True)
check("finish on a branch someone pushed to", (r.returncode, r.stderr), (0, ""))
tip = sh("git", "ls-remote", remote, "refs/heads/fog/u").stdout.split()[0]
check("it builds on what they pushed", (sh("git", "rev-parse", f"{tip}^").stdout.strip(), sh("git", "log", "-1", "--format=%s", tip).stdout.strip()), (pushed, "Second"))
check("HEAD is on it, and their file was brought up first", (sh("git", "rev-parse", "HEAD").stdout.strip() == tip, open("b.py").read()), (True, "x = 2\n"))
merge("fog/u")

# ---- two diffs: the fixes after the fog cleared, in a fog of their own ------
# (and no title: the pull request is the fog's until finish names it)
r = fog_pr("start", "--branch", "fog/w")
create = gh_calls()[-1]["args"]
check("start with no title", (r.returncode, create[create.index("--title") + 1].startswith("deep fog 20")), (0, True))
first = os.path.join(work, "first.diff")
open(first, "w").write("--- a/b.py\n+++ b/b.py\n@@ -1 +1 @@\n-x = 2\n+x = 3\n--- a/d.py\n+++ b/d.py\n@@ -0,0 +1 @@\n+d = 1\n")
open("d.py", "w").write("d = 2\n")
later = "--- a/b.py\n+++ b/b.py\n@@ -1 +1 @@\n-x = 3\n+x = 4\n--- a/d.py\n+++ b/d.py\n@@ -1 +1 @@\n-d = 1\n+d = 2\n"
r = subprocess.run([sys.executable, SCRIPT, "finish", "--diff", first, "--diff", "-"], input=later, capture_output=True, text=True)
check("finish with two diffs", (r.returncode, r.stderr), (0, ""))
tip = sh("git", "ls-remote", remote, "refs/heads/fog/w").stdout.split()[0]
check("the second goes on after the first", (sh("git", "show", f"{tip}:b.py").stdout, sh("git", "show", f"{tip}:d.py").stdout), ("x = 4\n", "d = 2\n"))
open("b.py", "w").write("x = 4\n")   # as the fogs would have left it
merge("fog/w")

# ---- a diff that does not go on: nothing is pushed --------------------------
fog_pr("start", "--title", "Third", "--branch", "fog/v")
before = sh("git", "ls-remote", remote, "refs/heads/fog/v").stdout.split()[0]
check("on fog/v", (sh("git", "branch", "--show-current").stdout.strip(), sh("git", "rev-parse", "HEAD").stdout.strip()), ("fog/v", before))
bad = "--- a/a.py\n+++ b/a.py\n@@ -1,2 +1,2 @@\n-nothing = 0\n+something = 1\n zero = 0\n"
r = subprocess.run([sys.executable, SCRIPT, "finish", "--diff", "-"], input=bad, capture_output=True, text=True)
check("a diff that does not go on", (r.returncode, "does not go onto the branch" in r.stderr), (1, True))
check("nothing was pushed, nor moved here", (sh("git", "ls-remote", remote, "refs/heads/fog/v").stdout.split()[0], sh("git", "rev-parse", "HEAD").stdout.strip()), (before, before))
check("and the pull request is still the fog's", fog_pr("show").returncode, 0)
check("drop", (fog_pr("drop").returncode, fog_pr("show").returncode), (0, 1))

# ---- splitting a diff: a removed line that starts with "--" ---------------
sys.path.insert(0, os.path.join(ROOT, "plugin"))
from kiri_fog_pr import files_of  # noqa: E402
two = "--- a/x.sql\n+++ b/x.sql\n@@ -1,2 +0,0 @@\n--- comment\n-++ two\n--- a/y\n+++ b/y\n@@ -0,0 +1 @@\n+y\n"
check("a removed `-- ` line is not the next file", [(o, n, len(h)) for o, n, h in files_of(two)], [("a/x.sql", "b/x.sql", 3), ("a/y", "b/y", 2)])

# ---- sync: after a merge, the same changes in the working tree (#133) -------
remote2 = os.path.join(work, "remote2.git")
sh("git", "init", "-q", "--bare", "-b", "main", remote2)
mine = os.path.join(work, "mine")
sh("git", "clone", "-q", remote2, mine)
os.chdir(mine)
for name, text in {"a.py": "a = 1\n", "b.py": "b = 1\n", "g.py": "g = 1\n"}.items():
    open(name, "w").write(text)
sh("git", "add", ".")
sh("git", "commit", "-q", "-m", "first")
sh("git", "push", "-q", "-u", "origin", "main")
first = sh("git", "rev-parse", "HEAD").stdout.strip()
r = fog_pr("sync")
check("sync with nothing new", (r.returncode, r.stdout.strip()), (0, "main is up to date with origin/main"))
# Here: a.py as the merged pull request has it (made from this working
# tree, #123), g.py changed further, a new file. Elsewhere: b.py gone, e.py
# new, g.py changed.
open("a.py", "w").write("a = 2\n")
open("g.py", "w").write("g = 'mine'\n")
open("n.py", "w").write("n = 1\n")
theirs = os.path.join(work, "theirs2")
sh("git", "clone", "-q", remote2, theirs)
open(os.path.join(theirs, "a.py"), "w").write("a = 2\n")
open(os.path.join(theirs, "g.py"), "w").write("g = 2\n")
open(os.path.join(theirs, "e.py"), "w").write("e = 1\n")
os.remove(os.path.join(theirs, "b.py"))
sh("git", "add", "-A", cwd=theirs)
sh("git", "commit", "-q", "-m", "merged", cwd=theirs)
sh("git", "push", "-q", "origin", "main", cwd=theirs)
merged = sh("git", "rev-parse", "HEAD", cwd=theirs).stdout.strip()
check("git pull would refuse", sh("git", "pull", "-q").returncode != 0, True)
r = fog_pr("sync")
check("sync", (r.returncode, r.stderr), (0, ""))
check("sync says what it did", r.stdout.strip(), f"main: {first[:9]}..{merged[:9]} from origin/main, 4 file(s): 1 were so in the working tree already, "
      "2 brought up; changed here too, the working tree's kept (see git diff): g.py")
check("HEAD moved", sh("git", "rev-parse", "HEAD").stdout.strip(), merged)
check("the working tree keeps its own", sh("git", "status", "--short").stdout.splitlines(), [" M g.py", "?? n.py"])
check("the files", (open("a.py").read(), os.path.exists("b.py"), open("e.py").read(), open("g.py").read()), ("a = 2\n", False, "e = 1\n", "g = 'mine'\n"))
# Not brought up: a commit of its own, the index, a branch with no upstream.
open(os.path.join(theirs, "a.py"), "w").write("a = 3\n")
sh("git", "commit", "-q", "-am", "later", cwd=theirs)
sh("git", "push", "-q", "origin", "main", cwd=theirs)
sh("git", "add", "n.py")
r = fog_pr("sync")
check("not with the index changed", (r.stdout.strip(), sh("git", "rev-parse", "HEAD").stdout.strip()), ("main: the index has changes, nothing changed", merged))
sh("git", "commit", "-q", "-m", "mine")
r = fog_pr("sync")
check("not with a commit of its own", (r.stdout.strip(), open("a.py").read()), ("main has commits that origin/main has not: nothing changed (pull by hand)", "a = 2\n"))
sh("git", "reset", "-q", merged)   # (n.py untracked again)
sh("git", "switch", "-q", "-c", "loose")
check("not on a branch with no upstream", fog_pr("sync").stdout.strip(), "loose has no upstream: nothing to bring up")
# `start` brings it up first, and says so only then.
sh("git", "switch", "-q", "main")
r = fog_pr("start", "--title", "Sync", "--branch", "fog/s")
check("start syncs first", (r.returncode, r.stdout.startswith("sync: main: "), open("a.py").read()), (0, True, "a = 3\n"))
check("on its new branch", sh("git", "branch", "--show-current").stdout.strip(), "fog/s")
r = fog_pr("drop")
sh("git", "switch", "-q", "main")   # (the person may switch: fog/s is an empty commit)
r = fog_pr("start", "--title", "Sync again", "--branch", "fog/s2")
check("start says nothing of an up-to-date branch", (r.returncode, r.stdout.startswith("branch: fog/s2")), (0, True))
fog_pr("drop")
sh("git", "switch", "-q", "main")

# ---- the repository's own rules (#201): .kiri/git.json, its PR template ------
os.makedirs(".kiri", exist_ok=True)
os.makedirs(".github", exist_ok=True)
json.dump({"fog_branch": "team/{agent}-{day}", "pr": {"draft": False}}, open(".kiri/git.json", "w"))
open(".github/pull_request_template.md", "w").write("## Why\n")
r = fog_pr("rules")
check("rules: what is given, all of it in force, an example, the template",
      (r.returncode, ".kiri/git.json: gives fog_branch, pr" in r.stdout, '"branch": "kiri/{date}-{time}"' in r.stdout,
       f"fog branch team/fog-{time.strftime('%Y-%m-%d')}" in r.stdout, "pull request template: .github/pull_request_template.md" in r.stdout),
      (0, True, True, True, True))
r = fog_pr("start")
made = sh("git", "branch", "--show-current").stdout.strip()
create = [c["args"] for c in gh_calls() if c["args"][:2] == ["pr", "create"]][-1]
draft = json.load(open(os.path.join(".git", "kiri", "pr", "current.json")))["draft"]
check("start: the repository's branch name, no draft, its template", (r.returncode, made, "--draft" in create, open(draft).read().count("## Why\n\n## Parts\n\n<!-- parts end")),
      (0, f"team/fog-{time.strftime('%Y-%m-%d')}", False, 1))
fog_pr("drop")
sh("git", "switch", "-q", "main")
json.dump({"push": False}, open(".kiri/git.json", "w"))
r = fog_pr("start")
check("push false: start opens no pull request", (r.returncode, "opens no pull requests" in r.stderr, sh("git", "branch", "--show-current").stdout.strip()), (1, True, "main"))
c = Client("--embed", KIRI)
c.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
text = c.tool("kiri_fog", action="enter")[0]
check("push false: the bridge says to commit the fog's diff with git", ("opens no pull requests" in text, "kiri_fog_pr.py start`" in text), (True, False))
c.tool("kiri_fog", action="clear")
c.close()
json.dump({"fog_branch": "bad {nope}"}, open(".kiri/git.json", "w"))
r = fog_pr("start")
check("a wrong .kiri/git.json: start says what is wrong", (r.returncode, "{nope} is not filled in" in r.stderr), (1, True))
r = fog_pr("rules")
check("a wrong .kiri/git.json: so does rules", (r.returncode, "{nope} is not filled in" in r.stderr), (1, True))
shutil.rmtree(".github")
os.remove(".kiri/git.json")
check("rules with none: kiri's own", (fog_pr("rules").stdout.splitlines()[0], fog_pr("rules").stdout.splitlines()[-1]),
      (".kiri/git.json: none here (kiri's own rules)", "pull request template: none (kiri's own)"))
shutil.rmtree(".kiri")

# ---- the SessionStart hook runs sync, where kiri keeps its files ------------
HOOK = os.path.join(ROOT, "plugin", "kiri_hook.py")
open(os.path.join(theirs, "a.py"), "w").write("a = 4\n")
sh("git", "commit", "-q", "-am", "for the hook", cwd=theirs)
sh("git", "push", "-q", "origin", "main", cwd=theirs)
plain = os.path.join(work, "plain")   # a repository kiri never wrote in
sh("git", "clone", "-q", remote2, plain)
sh("git", "reset", "-q", "--hard", "HEAD~1", cwd=plain)
for cwd in (plain, mine):
    subprocess.run([sys.executable, HOOK], input=json.dumps({"hook_event_name": "SessionStart", "session_id": "s1", "cwd": cwd}),
                   capture_output=True, text=True, cwd=cwd)
log = os.path.join(mine, ".git", "kiri", "sync.log")
for _ in range(100):
    if os.path.exists(log):
        break
    time.sleep(0.1)
check("the hook brings it up, in the background", (os.path.exists(log) and "from origin/main" in open(log).read(), open("a.py").read()), (True, "a = 4\n"))
check("not where kiri keeps no files", (os.path.exists(os.path.join(plain, ".git", "kiri")), open(os.path.join(plain, "a.py")).read()), (False, "a = 3\n"))

# ---- before #145, kiri_commit left HEAD on main and committed to a branch of
# the remote only (shared.json): sync goes onto it while it is open --------
sh("git", "switch", "-q", "-c", "kiri/old", cwd=theirs)
open(os.path.join(theirs, "e.py"), "w").write("e = 2\n")
sh("git", "commit", "-q", "-am", "an agent's", cwd=theirs)
sh("git", "push", "-q", "origin", "kiri/old", cwd=theirs)
old_tip = sh("git", "rev-parse", "HEAD", cwd=theirs).stdout.strip()
open("e.py", "w").write("e = 2\n")   # the agent's change, left here uncommitted
pr_state("kiri/old", "OPEN", "https://github.com/example/repo/pull/99")
json.dump({"remote": "origin", "base": "main", "branch": "kiri/old"}, open(os.path.join(".git", "kiri", "pr", "shared.json"), "w"))
r = fog_pr("sync")
check("sync goes onto the open branch of shared.json", (r.stdout.strip().startswith("main: onto kiri/old at "), sh("git", "branch", "--show-current").stdout.strip(),
      sh("git", "rev-parse", "HEAD").stdout.strip() == old_tip, sh("git", "status", "--short", "--untracked-files=no").stdout), (True, "kiri/old", True, " M g.py\n"))   # (g.py: the person's own, from before)
pr_state("kiri/old", "CLOSED")
r = fog_pr("sync")
check("a pull request closed unmerged: sync says so, and stays", (r.stdout.strip().endswith("was closed, not merged: still on it (switch by hand)"),
      sh("git", "branch", "--show-current").stdout.strip()), (True, "kiri/old"))

shutil.rmtree(work, ignore_errors=True)
print(f"{len(failures)} failure(s)" if failures else "all passed")
sys.exit(1 if failures else 0)

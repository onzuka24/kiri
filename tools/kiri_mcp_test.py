"""Tests for plugin/kiri_mcp.py: MCP round trips against a real kiri.

usage: python3 tools/kiri_mcp_test.py target/release/kiri
Part 1 runs the bridge with a private `kiri --embed`. Part 2 starts kiri with
a screen (a PTY) and `--listen`, and joins it with two bridges, as two agents
would; a bridge given neither finds that session (the plugin's way, #80).
Exits 1 if a check fails.
"""
import json, os, pty, select, shutil, socket, statistics, subprocess, sys, tempfile, threading, time

KIRI = os.path.abspath(shutil.which(sys.argv[1]) or sys.argv[1])
BRIDGE = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "plugin", "kiri_mcp.py")
failures = []

def check(what, got, want):
    if got != want:
        failures.append(what)
        print(f"FAIL {what}\n   got:  {got!r}\n   want: {want!r}")

class Client:
    """An MCP client over the stdio of one bridge process."""
    def __init__(self, *args, cmd=None, env=None):
        self.p = subprocess.Popen(cmd or [sys.executable, BRIDGE, *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", env=env)
        self.n = 0
    def send(self, method, params=None, notify=False):
        msg = {"jsonrpc": "2.0", "method": method, "params": params or {}}
        if not notify:
            self.n += 1
            msg["id"] = self.n
        self.p.stdin.write(json.dumps(msg) + "\n"); self.p.stdin.flush()
        return None if notify else json.loads(self.p.stdout.readline())
    def tool(self, name, **args):
        r = self.send("tools/call", {"name": name, "arguments": args})["result"]
        return r["content"][0]["text"], r["isError"]
    def close(self):
        self.p.stdin.close(); self.p.wait(timeout=5)

work = tempfile.mkdtemp(prefix="kmcp-")   # the socket is named relative to it: socket paths are limited
os.chdir(work)
# Sessions announce themselves under the state directory: a private one.
os.environ["XDG_STATE_HOME"] = os.path.join(work, "state")
SESSIONS = os.path.join(work, "state", "kiri", "sessions")

# ---- 0. the plugin's bridge starts nothing until a tool is called (#80) ---
lazy = Client("--kiri", KIRI)
lazy.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
lazy.send("tools/list")
check("no editor before the first call", subprocess.run(["pgrep", "-P", str(lazy.p.pid)], capture_output=True, text=True).stdout, "")
check("no session here: a private kiri", lazy.tool("kiri_agents")[0], "only you: this editor is private to you (--embed)")
check("now there is one", bool(subprocess.run(["pgrep", "-P", str(lazy.p.pid)], capture_output=True, text=True).stdout), True)
lazy.close()

# ---- 1. the protocol, and every tool, with a private editor -------------
c = Client("--embed", KIRI)
r = c.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
check("initialize", (r["result"]["protocolVersion"], r["result"]["serverInfo"]["name"], "tools" in r["result"]["capabilities"]), ("2025-06-18", "kiri", True))
check("initialized is a notification", c.send("notifications/initialized", notify=True), None)
check("ping", c.send("ping")["result"], {})
tools = c.send("tools/list")["result"]["tools"]
check("tools/list", [t["name"] for t in tools], ["kiri_list_buffers", "kiri_read", "kiri_replace", "kiri_substitute", "kiri_edit", "kiri_insert", "kiri_search", "kiri_write", "kiri_save", "kiri_commit", "kiri_agents", "kiri_fog", "kiri_wait_changes", "kiri_help"])
check("every tool has a schema", all(t["inputSchema"]["type"] == "object" and t["description"] for t in tools), True)
check("unknown method", c.send("nope")["error"]["code"], -32601)
check("unknown tool", c.send("tools/call", {"name": "rm", "arguments": {}})["error"]["code"], -32602)

open("a.py", "w").write("def add(a, b):\n    return a + b\n\nprint(add(1, 2))\n")
text, err = c.tool("kiri_read", path="a.py")
check("read", (text.splitlines()[:2], err), (["     1\tdef add(a, b):", "     2\t    return a + b"], False))
check("read a range", c.tool("kiri_read", path="a.py", start_line=4, end_line=4)[0].splitlines()[0], "     4\tprint(add(1, 2))")
check("read past the end", c.tool("kiri_read", path="a.py", start_line=9)[0].startswith(os.path.realpath("a.py") + ": no lines"), True)

text, err = c.tool("kiri_replace", path="a.py", old_text="return a + b", new_text="return a + b  # sum")
check("replace", (text.startswith("replaced 1 piece(s)") and "at line(s) 2 " in text, err), (True, False))
check("replace: gone", c.tool("kiri_replace", path="a.py", old_text="return a - b", new_text="x")[1], True)
text, err = c.tool("kiri_replace", path="a.py", old_text="add", new_text="x")
check("replace: not unique", ("occurs 2 times (at lines 1, 4)" in text and text.startswith("Nothing was changed."), err), (True, True))
check("replace over lines", c.tool("kiri_replace", path="a.py", old_text="b  # sum\n\nprint", new_text="b\n\n\nprint")[1], False)

text, err = c.tool("kiri_edit", path="a.py", start_line=1, end_line=1, new_text="def add(a: int, b: int) -> int:", expect="def add(a, b):")
check("edit", (text.startswith("replaced lines 1-1"), err), (True, False))
text, err = c.tool("kiri_edit", path="a.py", start_line=1, end_line=1, new_text="x", expect="def add(a, b):")
check("edit: conflict says what is there", ("     1\tdef add(a: int, b: int) -> int:" in text and "Nothing was changed" in text, err), (True, True))
check("edit: delete lines", c.tool("kiri_edit", path="a.py", start_line=3, end_line=4, new_text="", expect="\n")[1], False)
check("edit: bad range", c.tool("kiri_edit", path="a.py", start_line=3, end_line=2, new_text="", expect="")[1], True)

check("insert", c.tool("kiri_insert", path="a.py", line=1, text='"""math"""\n')[1], False)
check("append", c.tool("kiri_insert", path="a.py", line=6, text="print(add(3, 4))")[1], False)
check("insert out of range", c.tool("kiri_insert", path="a.py", line=99, text="x")[1], True)
check("insert into a new file", c.tool("kiri_insert", path="new/b.txt", line=1, text="first\nsecond")[1], False)
check("search", c.tool("kiri_search", path="a.py", pattern=r"add\(\d")[0].splitlines(), ["     5\tprint(add(1, 2))", "     6\tprint(add(3, 4))"])
check("search: none", c.tool("kiri_search", path="a.py", pattern="zzz")[0], "no matches")
check("bad arguments", c.tool("kiri_read")[1], True)

check("not on disk before save", open("a.py").read().startswith("def add(a, b):"), True)
check("save", c.tool("kiri_save", path="a.py")[1], False)
check("on disk after save", open("a.py").read(), '"""math"""\n\ndef add(a: int, b: int) -> int:\n    return a + b\nprint(add(1, 2))\nprint(add(3, 4))\n')

# Many changes with one call: several pieces of text, or every match of a
# regular expression; all of them or none; saved in the same call.
open("m.py", "w").write("def f1(x):\n    return x + 1\n\ndef f2(x):\n    return x + 2\n\ndef f3(x):\n    return x + 3\n\nprint(f1(1), f2(2), f3(3))\n")
text, err = c.tool("kiri_replace", path="m.py", edits=[{"old_text": "x + 3", "new_text": "x * 3"}, {"old_text": "x + 1", "new_text": "x * 1"}])
check("replace: several", ("replaced 2 piece(s)" in text and "at line(s) 2, 8 " in text, err), (True, False))
text, err = c.tool("kiri_replace", path="m.py", edits=[{"old_text": "x + 2", "new_text": "x * 2"}, {"old_text": "x + 9", "new_text": "y"}, {"old_text": "def", "new_text": "d"}])
check("replace: one bad, none made", ("edit 2: old_text is not in the file" in text and "edit 3: old_text occurs 3 times" in text, err), (True, True))
check("replace: overlap", "overlap" in c.tool("kiri_replace", path="m.py", edits=[{"old_text": "x + 2", "new_text": "a"}, {"old_text": "+ 2\n", "new_text": "b"}])[0], True)
check("replace: nothing given", c.tool("kiri_replace", path="m.py")[1], True)
check("still unsaved and unchanged", (open("m.py").read().count("+"), c.tool("kiri_read", path="m.py", start_line=5, end_line=5)[0].splitlines()[0]), (3, "     5\t    return x + 2"))
text, err = c.tool("kiri_substitute", path="m.py", pattern=r"\bf(\d)\b", replacement=r"fn_\1", count=5)
check("substitute: count differs, none made", ("6 matches, not 5" in text and "lines 1, 4, 7, 10, 10, 10" in text, err), (True, True))
text, err = c.tool("kiri_substitute", path="m.py", pattern=r"\bf(\d)\b", replacement=r"fn_\1", count=6, save=True)
check("substitute", ("replaced 6 match(es)" in text and text.endswith(", saved"), err), (True, False))
check("substitute: on disk", open("m.py").read(), "def fn_1(x):\n    return x * 1\n\ndef fn_2(x):\n    return x + 2\n\ndef fn_3(x):\n    return x * 3\n\nprint(fn_1(1), fn_2(2), fn_3(3))\n")
text, err = c.tool("kiri_substitute", path="m.py", pattern=r"^(def fn_\d\(x\):)$", replacement="\\1\n    assert x >= 0", save=True)
check("substitute: adding a line after each match", (err, open("m.py").read().count("    assert x >= 0\n    return")), (False, 3))
check("substitute: no match", c.tool("kiri_substitute", path="m.py", pattern="zzz", replacement="y")[1], True)
check("substitute: bad regex", "bad regular expression" in c.tool("kiri_substitute", path="m.py", pattern="(", replacement="y")[0], True)
check("substitute: bad group", "bad replacement" in c.tool("kiri_substitute", path="m.py", pattern="x", replacement="\\9")[0], True)
check("one undo step for a whole call", c.tool("kiri_read", path="m.py", start_line=1, end_line=2)[0].splitlines()[:2], ["     1\tdef fn_1(x):", "     2\t    assert x >= 0"])
check("insert and save at once", (c.tool("kiri_insert", path="m.py", line=1, text="# m", save=True)[0].endswith(", saved"), open("m.py").read().startswith("# m\ndef fn_1")), (True, True))
# Writing a whole file: only one whose whole content the caller has seen.
check("write a new file", (c.tool("kiri_write", path="w.txt", content="one\ntwo\n", save=True)[1], open("w.txt").read()), (False, "one\ntwo\n"))
text, err = c.tool("kiri_write", path="m.py", content="x\n")
check("write without reading first", ("read the whole file with kiri_read first" in text, err), (True, True))
c.tool("kiri_read", path="m.py", start_line=1, end_line=2)
check("a partial read is not enough", c.tool("kiri_write", path="m.py", content="x\n")[1], True)
c.tool("kiri_read", path="m.py")
c.tool("kiri_replace", path="m.py", old_text="return x * 3", new_text="return x * 33")
check("own edits keep the right to write", c.tool("kiri_write", path="m.py", content="# all new\n", save=True)[1], False)
check("written", open("m.py").read(), "# all new\n")
check("edit and save at once", (c.tool("kiri_edit", path="m.py", start_line=1, end_line=1, new_text="# M", expect="# all new", save=True)[1], open("m.py").read()), (False, "# M\n"))
listing = c.tool("kiri_list_buffers")[0]
check("list buffers", (os.path.realpath("a.py") in listing, "b.txt\tversion" in listing and "(unsaved changes)" in listing), (True, True))
check("wait needs a shared session", c.tool("kiri_wait_changes", timeout_seconds=0.1)[1], True)
# The help (#94): English unless asked, a topic by name, a list for several.
text, err = c.tool("kiri_help")
check("help: the contents", (text.startswith("# kiri help"), err), (True, False))
text, err = c.tool("kiri_help", topic="'helplang'")
check("help: a topic", (text.startswith("### ") and "'helplang'" in text.splitlines()[0], err), (True, False))
check("help: in Japanese", c.tool("kiri_help", topic="'helplang'", lang="ja")[0] != text, True)
check("help: several", "topics match" in c.tool("kiri_help", topic="help")[0], True)
check("help: none", c.tool("kiri_help", topic="no-such-topic-anywhere")[1], True)
c.close()

# ---- 2. two agents in one session that has a screen ----------------------
open("s.py", "w").write("alpha = 1\nbeta = 2\ngamma = 3\n")
pid, fd = pty.fork()
if pid == 0:
    os.environ["TERM"] = "xterm"; os.execv(KIRI, [KIRI, "--clean", "--listen", "k.sock", "s.py"])
def reader():   # a terminal always reads what is drawn
    while True:
        try:
            if select.select([fd], [], [], 0.1)[0] and not os.read(fd, 65536): return
        except OSError: return
threading.Thread(target=reader, daemon=True).start()
for _ in range(50):
    if os.path.exists("k.sock"): break
    time.sleep(0.05)
check("the session is announced", [json.load(open(os.path.join(SESSIONS, f)))["socket"] for f in os.listdir(SESSIONS)], [os.path.join(os.path.realpath(work), "k.sock")])
a, b = Client("--socket", "k.sock", "--name", "alice"), Client("--socket", "k.sock", "--name", "bob")
for x in (a, b):
    x.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
check("A reads", a.tool("kiri_read", path="s.py")[0].splitlines()[0], "     1\talpha = 1")
# A bridge given neither --socket nor --embed, in a directory below the
# session's: it finds the session. A file of a session that is gone goes.
os.makedirs("sub", exist_ok=True)
json.dump({"socket": "/nonexistent.sock", "cwd": work, "pid": 999999, "started": 0}, open(os.path.join(SESSIONS, "999999.json"), "w"))
found = subprocess.Popen([sys.executable, BRIDGE, "--kiri", "/nonexistent"], cwd="sub", stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
found.stdin.write(json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "kiri_list_buffers", "arguments": {}}}) + "\n"); found.stdin.flush()
check("found the session", json.loads(found.stdout.readline())["result"]["content"][0]["text"].splitlines()[-1], f"on screen: {os.path.realpath('s.py')}")
found.stdin.close(); found.wait(timeout=5)
check("a gone session's file is removed", sorted(os.listdir(SESSIONS)), [f"{pid}.json"])
# Who is here (#81): both agents, by name; A was last at s.py, B nowhere yet.
b.tool("kiri_list_buffers")
rows = a.tool("kiri_agents")[0].splitlines()
check("two agents", (rows[0], [r.split("\t")[0] for r in rows[1:]], rows[1].split("\t")[2]), ("2 agent(s) connected now:", ["alice (you)", "bob"], os.path.realpath("s.py")))
# B waits for a change while A edits; then both change different lines.
got = {}
t = threading.Thread(target=lambda: got.update(wait=b.tool("kiri_wait_changes", timeout_seconds=5)))
t.start(); time.sleep(0.3)
check("A replaces", a.tool("kiri_replace", path="s.py", old_text="alpha = 1", new_text="alpha = 10")[1], False)
t.join(timeout=6)
check("B is told", got.get("wait"), (f"changed: {os.path.realpath('s.py')}", False))
check("B's watch is not one more agent", a.tool("kiri_agents")[0].splitlines()[0], "2 agent(s) connected now:")
check("B replaces another line", b.tool("kiri_replace", path="s.py", old_text="gamma = 3", new_text="gamma = 30")[1], False)
# The same line: the second one learns what it holds now, and goes on.
check("A edits line 2", a.tool("kiri_edit", path="s.py", start_line=2, end_line=2, new_text="beta = 20", expect="beta = 2")[1], False)
text, err = b.tool("kiri_edit", path="s.py", start_line=2, end_line=2, new_text="beta = 200", expect="beta = 2")
check("B's edit of line 2 is refused", ("     2\tbeta = 20" in text, err), (True, True))
check("B retries on what is there", b.tool("kiri_edit", path="s.py", start_line=2, end_line=2, new_text="beta = 200", expect="beta = 20")[1], False)
# A file that is not on screen; the screen stays where it was.
check("A makes another file", a.tool("kiri_insert", path="other.txt", line=1, text="hello")[1], False)
a.tool("kiri_read", path="s.py"); b.tool("kiri_replace", path="s.py", old_text="gamma = 30", new_text="gamma = 31")
text, err = a.tool("kiri_write", path="s.py", content="wiped\n")
check("a write after someone else's change is refused", ("changed after you last read it" in text, err), (True, True))
b.tool("kiri_replace", path="s.py", old_text="gamma = 31", new_text="gamma = 30")
check("the screen still shows s.py", a.tool("kiri_list_buffers")[0].splitlines()[-1], f"on screen: {os.path.realpath('s.py')}")
a.tool("kiri_save", path="s.py"); a.tool("kiri_save", path="other.txt")
check("the session's file", open("s.py").read(), "alpha = 10\nbeta = 200\ngamma = 30\n")
check("the other file", open("other.txt").read(), "hello\n")
a.close(); b.close()
os.write(fd, b":qa!\r")
for _ in range(50):
    if os.waitpid(pid, os.WNOHANG)[0]: break
    time.sleep(0.05)
else:
    os.kill(pid, 9); failures.append("kiri did not quit")
check("the session file goes with it", os.listdir(SESSIONS), [])

# ---- 3. each agent commits its own changes, and only those ----------------
os.environ.update(GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.com", GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.com")
def git(*args):
    return subprocess.run(["git", *args], capture_output=True, text=True).stdout
os.mkdir("repo"); os.chdir("repo")
SRC = "def one():\n    return 1\n\n\ndef two():\n    x = 2\n    return x\n\n\ndef three():\n    return 3\n"
open("f.py", "w").write(SRC)
git("init", "-q"); git("add", "f.py"); git("commit", "-q", "-m", "start")
pid, fd = pty.fork()
if pid == 0:
    os.environ["TERM"] = "xterm"; os.execv(KIRI, [KIRI, "--clean", "--listen", "k.sock", "f.py"])
threading.Thread(target=reader, daemon=True).start()
for _ in range(50):
    if os.path.exists("k.sock"): break
    time.sleep(0.05)
a, b = Client("--socket", "k.sock"), Client("--socket", "k.sock")
check("nothing to commit yet", a.tool("kiri_commit", message="x")[1], True)
a.tool("kiri_replace", path="f.py", old_text="return 1", new_text="return 10")
b.tool("kiri_replace", path="f.py", old_text="return 3", new_text="return 30")
a.tool("kiri_insert", path="notes.txt", line=1, text="by A")
# B adds a line right under one that A changes and has not committed.
a.tool("kiri_replace", path="f.py", old_text="x = 2", new_text="x = 20")
b.tool("kiri_insert", path="f.py", line=7, text="    x += 1")
text, err = a.tool("kiri_commit", message="A: one and two")
check("A commits", (text.startswith("committed ") and "f.py, notes.txt" in text, err), (True, False))
check("A's commit has A's changes only", git("show", "HEAD:f.py"), SRC.replace("return 1", "return 10").replace("x = 2", "x = 20"))
check("A's commit has the new file", git("show", "HEAD:notes.txt"), "by A\n")
diff = git("diff", "HEAD", "--", "f.py")
check("what is left in the work tree is B's", ("+    return 30" in diff and "+    x += 1" in diff, "return 10" in diff), (True, False))
check("B commits", b.tool("kiri_commit", message="B: three")[1], False)
both = SRC.replace("return 1", "return 10").replace("x = 2", "x = 20\n    x += 1").replace("return 3", "return 30")
check("HEAD is what the editor holds", (git("show", "HEAD:f.py"), open("f.py").read(), git("status", "--porcelain", "--untracked-files=no")), (both, both, ""))
check("two commits, one each", git("log", "--format=%s").split(), ["B:", "three", "A:", "one", "and", "two", "start"])
check("nothing left for A", a.tool("kiri_commit", message="again")[1], True)
# B changes what A has just added: B cannot commit that before A does.
a.tool("kiri_insert", path="f.py", line=13, text="\n\ndef four():\n    return 4")
b.tool("kiri_replace", path="f.py", old_text="return 4", new_text="return 40")
text, err = b.tool("kiri_commit", message="B: four")
check("B's change on top of A's is refused", ("Nothing was committed" in text and "not committed yet" in text, err), (True, True))
check("HEAD did not move", git("log", "--format=%s", "-1").strip(), "B: three")
check("waiting does not help while A has not committed", "waited 0.6 seconds" in b.tool("kiri_commit", message="B: four", wait_seconds=0.6)[0], True)
# B waits for A's commit, and its own then goes in.
got = {}
t = threading.Thread(target=lambda: got.update(b=b.tool("kiri_commit", message="B: four", wait_seconds=10)))
t.start(); time.sleep(0.4)
check("A commits first", a.tool("kiri_commit", message="A: four")[1], False)
t.join(timeout=12)
check("then B's goes in", got.get("b", ("", True))[1], False)
check("HEAD is the editor again", (git("show", "HEAD:f.py").endswith("def four():\n    return 40\n"), git("status", "--porcelain", "--untracked-files=no")), (True, ""))
check("only B's line in B's commit", [l for l in git("show", "--format=", "HEAD").splitlines() if l[:1] in "+-" and l[:3] not in ("+++", "---")], ["-    return 4", "+    return 40"])
# A whole-file write by B: only the lines B changed go into B's commit.
b.tool("kiri_read", path="f.py")
whole = b.tool("kiri_read", path="f.py")[0]
body = "\n".join(l.split("\t", 1)[1] for l in whole.split("\n\n(")[0].splitlines())
check("B rewrites the whole file", b.tool("kiri_write", path="f.py", content=body.replace("return 30", "return 31") + "\n")[1], False)
check("B commits", b.tool("kiri_commit", message="B: 31")[1], False)
check("only the changed line", [l for l in git("show", "--format=", "HEAD").splitlines() if l[:1] in "+-" and l[:3] not in ("+++", "---")], ["-    return 30", "+    return 31"])
# The user undoes an agent's change in the editor: it is not committed.
a.tool("kiri_replace", path="f.py", old_text="return 20", new_text="return 21", save=True)   # (not there: no-op)
a.tool("kiri_replace", path="f.py", old_text="def three():", new_text="def three():  # by A")
a.tool("kiri_replace", path="f.py", old_text="def one():", new_text="def one():  # by A")
os.write(fd, b"u"); time.sleep(0.3)   # the user takes back the last one
text, err = a.tool("kiri_commit", message="A: three")
check("an undone change is left out", ("Not committed, because they were undone" in text, err), (True, False))
check("only the change still in the editor", [l for l in git("show", "--format=", "HEAD").splitlines() if l[:1] in "+-" and l[:3] not in ("+++", "---")], ["-def three():", "+def three():  # by A"])
check("HEAD is the editor", git("status", "--porcelain", "--untracked-files=no"), "")
a.tool("kiri_replace", path="f.py", old_text="def three():  # by A", new_text="def three():")
os.write(fd, b"u"); time.sleep(0.3)
check("all undone: nothing to commit", "were undone in the editor" in a.tool("kiri_commit", message="x")[0], True)
# Two agents add to the same list, B after A's line, and B commits first
# (#46, second run): A's line still goes before B's in HEAD, as in the
# editor (A added it when the next line was the closing bracket).
open("cases.py", "w").write("CASES = [\n    'x',\n]\n")
git("add", "cases.py"); git("commit", "-q", "-m", "cases")
a.tool("kiri_insert", path="cases.py", line=3, text="    'a',")
b.tool("kiri_insert", path="cases.py", line=4, text="    'b',")      # after A's line
check("B commits first", b.tool("kiri_commit", message="B: b", paths=["cases.py"])[1], False)
check("A commits", a.tool("kiri_commit", message="A: a", paths=["cases.py"])[1], False)
check("HEAD is in the editor's order", git("show", "HEAD:cases.py"), "CASES = [\n    'x',\n    'a',\n    'b',\n]\n")
check("nothing left over", git("status", "--porcelain", "--untracked-files=no"), "")
# An agent changes its own change, and changes it back (#46, second run):
# what is committed is the net change.
open("g.py", "w").write("def g():\n    return 1\n\n\ndef h():\n    return 2\n")
git("add", "g.py"); git("commit", "-q", "-m", "g")
a.tool("kiri_replace", path="g.py", old_text="    return 1", new_text="    return 10\n    # ten")
a.tool("kiri_replace", path="g.py", old_text="return 10", new_text="return 11")
a.tool("kiri_replace", path="g.py", old_text="return 2", new_text="return 20")
a.tool("kiri_replace", path="g.py", old_text="return 20", new_text="return 2")   # back as it was
text, err = a.tool("kiri_commit", message="A: g", paths=["g.py"])
check("the net change is committed", (err, [l for l in git("show", "--format=", "HEAD").splitlines() if l[:1] in "+-" and l[:3] not in ("+++", "---")]),
      (False, ["-    return 1", "+    return 11", "+    # ten"]))
a.tool("kiri_replace", path="g.py", old_text="return 11", new_text="return 12")
a.tool("kiri_replace", path="g.py", old_text="return 12", new_text="return 11")
check("a change and its undoing: nothing to commit", "no changes" in a.tool("kiri_commit", message="x", paths=["g.py"])[0], True)
check("HEAD is the editor", git("status", "--porcelain", "--untracked-files=no"), "")
# Only some files; a file outside any repository.
a.tool("kiri_insert", path="notes.txt", line=2, text="more"); a.tool("kiri_replace", path="f.py", old_text="return 10", new_text="return 11")
check("commit one file of two", a.tool("kiri_commit", message="A: notes", paths=["notes.txt"])[1], False)
check("the other is still to commit", (git("show", "--format=", "--name-only", "HEAD").split(), a.tool("kiri_commit", message="A: eleven")[1]), (["notes.txt"], False))
a.close(); b.close()
os.write(fd, b":qa!\r")
for _ in range(50):
    if os.waitpid(pid, os.WNOHANG)[0]: break
    time.sleep(0.05)
else:
    os.kill(pid, 9); failures.append("kiri did not quit (commits)")
os.chdir(work)
c = Client("--embed", KIRI)
c.tool("kiri_insert", path="loose.txt", line=1, text="x")
check("not in a repository", "not in a git repository" in c.tool("kiri_commit", message="x")[0], True)
c.close()

# ---- 4. deep fog, with no screen, as an AI alone would use it ------------
os.chdir(work)
open("d.py", "w").write("alpha = 1\nbeta = 2\n")
c = Client("--embed", KIRI)
c.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
check("the fog is off at first", c.tool("kiri_fog")[0], "deep fog is off: nothing changed")
check("enter", c.tool("kiri_fog", action="enter"), ("deep fog is on: nothing changed", False))
names = [t["name"] for t in c.send("tools/list")["result"]["tools"]]
check("kiri_commit is not offered in the fog", ("kiri_commit" in names, "kiri_fog" in names), (False, True))
c.tool("kiri_replace", path="d.py", old_text="alpha = 1", new_text="alpha = 10")
c.tool("kiri_insert", path="d.py", line=3, text="gamma = 3", save=True)
check("an edit is still refused when its text changed", c.tool("kiri_replace", path="d.py", old_text="alpha = 1\n", new_text="x")[1], True)
check("kiri_commit is refused in the fog", "deep fog" in c.tool("kiri_commit", message="x")[0], True)
text, err = c.tool("kiri_fog")
check("status", (text.splitlines()[0], text.splitlines()[1].endswith("d.py\t+2 -1")), ("deep fog is on. Changed since it came:", True))
check("status with a path gives that file's diff", "-alpha = 1\n+alpha = 10\n" in c.tool("kiri_fog", path="d.py")[0], True)
text, err = c.tool("kiri_fog", action="clear")
check("clear gives the diff of it all", ("deep fog cleared. Changed since it came:" in text, " beta = 2\n+gamma = 3\n" in text, err), (True, True, False))
check("after it, the fog is off and kiri_commit is back", (c.tool("kiri_fog")[0].startswith("deep fog is off"), "kiri_commit" in [t["name"] for t in c.send("tools/list")["result"]["tools"]]), (True, True))
c.close()
# `--tools`: only the tools named are offered, and only they can be called.
c = Client("--embed", KIRI, "--tools", "kiri_read,kiri_replace")
c.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
check("--tools", [t["name"] for t in c.send("tools/list")["result"]["tools"]], ["kiri_read", "kiri_replace"])
check("a tool not offered cannot be called", c.send("tools/call", {"name": "kiri_fog", "arguments": {}})["error"]["code"], -32602)
c.close()
bad = subprocess.run([sys.executable, BRIDGE, "--embed", KIRI, "--tools", "kiri_read,kiri_nope"], capture_output=True, text=True, input="")
check("an unknown tool name is an error", (bad.returncode, "unknown tools: kiri_nope" in bad.stderr), (2, True))

# ---- 5. sessions as equals in one fog (#88), on a kiri with a screen -------
os.chdir(work)
open("p.py", "w").write("one = 1\ntwo = 2\n")
pid, fd = pty.fork()
if pid == 0:
    os.environ["TERM"] = "xterm"; os.execv(KIRI, [KIRI, "--clean", "--listen", "q.sock", "p.py"])
threading.Thread(target=reader, daemon=True).start()
for _ in range(50):
    if os.path.exists("q.sock"): break
    time.sleep(0.05)
a, b = Client("--socket", "q.sock", "--name", "alice", "--fog", "peer"), Client("--socket", "q.sock", "--name", "bob", "--fog", "peer")
for x in (a, b):
    x.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
fog = [t for t in a.send("tools/list")["result"]["tools"] if t["name"] == "kiri_fog"][0]
check("--fog peer offers join, status and leave", fog["inputSchema"]["properties"]["action"]["enum"], ["join", "status", "leave"])
check("--fog peer hides enter and clear", (a.tool("kiri_fog", action="enter")[1], a.tool("kiri_fog", action="clear")[1], a.tool("kiri_fog")[0]), (True, True, "deep fog is off: nothing changed"))
text, err = a.tool("kiri_fog", action="join")
check("the first join brings the fog", (text.startswith("joined the deep fog: you brought it"), err), (True, False))
check("the second only joins", b.tool("kiri_fog", action="join")[0].startswith("joined the deep fog: 2 member(s) now"), True)
check("both are in the fog", [r.endswith("\tin the deep fog") for r in a.tool("kiri_agents")[0].splitlines()[1:]], [True, True])
a.tool("kiri_replace", path="p.py", old_text="one = 1", new_text="one = 10")
b.tool("kiri_insert", path="p.py", line=3, text="three = 3", save=True)
check("kiri_commit is refused in the fog", "deep fog" in b.tool("kiri_commit", message="x")[0], True)
text, err = a.tool("kiri_fog", action="leave")
check("the first to leave gets no diff", (text.startswith("left the deep fog; 1 other member(s) still in it"), "+one = 10" in text, err), (True, False, False))
text, err = b.tool("kiri_fog", action="leave")
check("the last to leave gets the diff", (text.startswith("you were the last to leave: the deep fog cleared"), "-one = 1\n+one = 10\n" in text, "+three = 3\n" in text, err), (True, True, True, False))
check("then the fog is off", b.tool("kiri_fog")[0], "deep fog is off: nothing changed")
check("leaving again is refused", b.tool("kiri_fog", action="leave")[1], True)
a.close(); b.close()
os.write(fd, b":qa!\r")
for _ in range(50):
    if os.waitpid(pid, os.WNOHANG)[0]: break
    time.sleep(0.05)
else:
    os.kill(pid, 9); failures.append("kiri did not quit (peers)")

# ---- 6. Claude Code's state from its hooks (#104) --------------------------
# A stand-in for Claude Code (a script named `claude`): `claude hooks` runs
# the hook once per line of its standard input, as Claude Code runs it at an
# event, and says the hook's exit code; `claude bridge ...` runs the bridge.
os.chdir(work)
HOOK = os.path.join(os.path.dirname(BRIDGE), "kiri_hook.py")
os.mkdir("fake")
open("fake/claude", "w").write('if [ "$1" = bridge ]; then shift; "$PY" "$BRIDGE" "$@"; exit; fi\n'
                               'while IFS= read -r line; do printf "%s\\n" "$line" | "$PY" "$HOOK"; echo "exit $?"; done\n')
FAKE = ["/bin/sh", os.path.join(work, "fake", "claude")]
env = dict(os.environ, PY=sys.executable, HOOK=HOOK, BRIDGE=BRIDGE, KIRI_CELL="c2")
def ev(name, sid="s-1", **kw):
    return {"session_id": sid, "cwd": work, "hook_event_name": name, **kw}
def hook_alone(event):
    r = subprocess.run([sys.executable, HOOK], input=event if isinstance(event, str) else json.dumps(event), capture_output=True, text=True)
    return r.returncode, r.stdout, r.stderr
check("no kiri here: the hook says nothing and exits 0", hook_alone(ev("UserPromptSubmit", sid="s-0", prompt="hi")), (0, "", ""))
check("not JSON: nothing, and 0", hook_alone("{oops"), (0, "", ""))
open("h.py", "w").write("x = 1\n")
pid, fd = pty.fork()
if pid == 0:
    os.environ["TERM"] = "xterm"; os.execv(KIRI, [KIRI, "--clean", "--listen", "h.sock", "h.py"])
threading.Thread(target=reader, daemon=True).start()
for _ in range(50):
    if os.path.exists("h.sock"): break
    time.sleep(0.05)
def ask(method, **params):
    s = socket.socket(socket.AF_UNIX); s.connect("h.sock"); f = s.makefile("rw")
    f.write(json.dumps({"id": 1, "method": method, "params": params}) + "\n"); f.flush()
    r = json.loads(f.readline()); s.close()
    return r.get("result", r)
claude = subprocess.Popen(FAKE + ["hooks"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)
def hook(name, **kw):
    claude.stdin.write(json.dumps(ev(name, **kw)) + "\n"); claude.stdin.flush()
    return claude.stdout.readline().strip()   # anything the hook printed would come first
def mine():
    return [(a["state"], a["session_id"], a["cell"], a["connection"]) for a in ask("agents")["agents"] if a.get("claude_pid") == claude.pid]
check("SessionStart: waiting for a prompt, before any bridge", (hook("SessionStart", source="startup"), mine()), ("exit 0", [("reply", "s-1", "c2", None)]))
for name, kw, want in [
    ("UserPromptSubmit", {"prompt": "go"}, "working"),
    ("PermissionRequest", {"tool_name": "Bash", "tool_input": {"command": "ls"}}, "permission"),
    ("PostToolUse", {"tool_name": "Bash"}, "working"),
    ("PostToolUse", {"tool_name": "Read"}, "working"),
    ("Notification", {"notification_type": "permission_prompt", "message": "Claude needs your permission"}, "permission"),
    ("Notification", {"notification_type": "auth_success"}, "permission"),
    ("PostToolUse", {"tool_name": "Bash", "agent_id": "sub-1"}, "permission"),   # a subagent's: not looked at
    ("PostToolUse", {"tool_name": "Bash"}, "working"),
    ("Notification", {"notification_type": "elicitation_dialog"}, "permission"),
    ("Stop", {}, "reply"),
    ("SubagentStop", {"agent_id": "sub-1"}, "reply"),
    ("UserPromptSubmit", {"prompt": "more"}, "working"),
    ("Notification", {"notification_type": "idle_prompt"}, "reply"),
]:
    check(f"{name} {kw.get('notification_type', '')}".strip(), (hook(name, **kw), [r[0] for r in mine()]), ("exit 0", [want]))
# The bridge under another `claude` says its pid; that session's state goes
# on the bridge's row, and kiri_agents shows both.
br = Client(cmd=FAKE + ["bridge", "--socket", "h.sock", "--name", "b1"], env=env)
br.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
br.tool("kiri_list_buffers")
row = [a for a in ask("agents")["agents"] if a["name"] == "b1"]
check("the bridge says which claude runs it", [(a["claude_pid"], a["cell"]) for a in row], [(br.p.pid, "c2")])
ask("agent_state", claude_pid=br.p.pid, session_id="s-2", state="permission", cwd=work)
rows = br.tool("kiri_agents")[0].splitlines()
check("kiri_agents: the states", (rows[0], sorted(r.split("\t")[0::3] for r in rows[1:])),
      ("2 agent(s) connected now:", [["(Claude Code c2)", "waiting for the person's next prompt"], ["b1 (you)", "waiting for the person to allow a tool"]]))
br.close()
check("SessionEnd: forgotten", (hook("SessionEnd", reason="exit"), mine()), ("exit 0", []))
# What a hook costs: Claude Code runs PostToolUse after every tool.
def timed(name, n=10, **kw):
    ts = []
    for _ in range(n):
        t = time.perf_counter(); hook(name, **kw); ts.append((time.perf_counter() - t) * 1000)
    return statistics.median(ts)
hook("SessionStart", sid="s-3")
sent = timed("UserPromptSubmit", sid="s-3", prompt="x")
quiet = timed("PostToolUse", sid="s-3", tool_name="Read")
bare = statistics.median([(lambda t: (subprocess.run([sys.executable, "-c", "pass"]), (time.perf_counter() - t) * 1000)[1])(time.perf_counter()) for _ in range(10)])
print(f"hook, median of 10: a state sent {sent:.0f} ms; PostToolUse while at work {quiet:.0f} ms; python3 doing nothing {bare:.0f} ms")
# A `claude` that goes without SessionEnd: forgotten when `agents` is asked.
check("at work before it goes", [r[0] for r in mine()], ["working"])
claude.stdin.close(); claude.wait(timeout=5)
check("gone with its process", [a for a in ask("agents")["agents"] if a.get("claude_pid") == claude.pid], [])
os.write(fd, b":qa!\r")
for _ in range(50):
    if os.waitpid(pid, os.WNOHANG)[0]: break
    time.sleep(0.05)
else:
    os.kill(pid, 9); failures.append("kiri did not quit (hooks)")

os.chdir("/"); shutil.rmtree(work, ignore_errors=True)
print(f"{'FAILED: ' + ', '.join(failures) if failures else 'ok: all MCP checks passed'}")
sys.exit(1 if failures else 0)

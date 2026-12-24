"""Tests for plugin/kiri_mcp.py: MCP round trips against a real kiri.

usage: python3 tools/kiri_mcp_test.py target/release/kiri
Part 1 runs the bridge with a private `kiri --embed`. Part 2 starts kiri with
a screen (a PTY) and `--listen`, and joins it with two bridges, as two agents
would; a bridge given neither finds that session (the plugin's way, #80).
Exits 1 if a check fails.
"""
import base64, glob, json, os, pty, re, select, shutil, socket, statistics, subprocess, sys, tempfile, threading, time

KIRI = os.path.abspath(shutil.which(sys.argv[1]) or sys.argv[1])
BRIDGE = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "plugin", "kiri_mcp.py")
failures = []

def check(what, got, want):
    if got != want:
        failures.append(what)
        print(f"FAIL {what}\n   got:  {got!r}\n   want: {want!r}")

def version(text):
    """The version of the file a tool's answer tells (the last one in it)."""
    return int(re.findall(r"version (\d+)", text)[-1])

class Client:
    """An MCP client over the stdio of one bridge process."""
    def __init__(self, *args, cmd=None, env=None, cwd=None):
        self.p = subprocess.Popen(cmd or [sys.executable, BRIDGE, *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", env=env, cwd=cwd)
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
os.environ.pop("KIRI_SOCKET", None)   # given by a kiri this runs under (#108): not ours
SESSIONS = os.path.join(work, "state", "kiri", "sessions")

# ---- 0. the plugin's bridge starts nothing until a tool is called (#80) ---
lazy = Client("--kiri", KIRI)
lazy.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
lazy.send("tools/list")
check("no editor before the first call", subprocess.run(["pgrep", "-P", str(lazy.p.pid)], capture_output=True, text=True).stdout, "")
# ... and says so once, with the first result (#112).
text = lazy.tool("kiri_agents")[0]
check("no session here: a private kiri, and the first result says so",
      (text.startswith("only you: this editor is private to you (--embed)\n\n"), f"No shared kiri session for {os.getcwd()}: using a private kiri." in text),
      (True, True))
check("said only once", lazy.tool("kiri_agents")[0], "only you: this editor is private to you (--embed)")
check("the buffers say private", lazy.tool("kiri_list_buffers")[0].splitlines()[-1].startswith("session: private to you"), True)
check("now there is one", bool(subprocess.run(["pgrep", "-P", str(lazy.p.pid)], capture_output=True, text=True).stdout), True)
lazy.close()

# ---- 0b. the client's roots say where the agent works (#167) --------------
# Antigravity starts a plugin's MCP server in the plugin's directory: the
# bridge asks the client for its roots once initialized, and works there.
os.makedirs("proj"); os.makedirs("plug")
open("proj/r.txt", "w").write("in the project\n")
rooted = Client("--kiri", KIRI, cwd=os.path.join(work, "plug"))
rooted.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {"roots": {"listChanged": True}}, "clientInfo": {"name": "test", "version": "0"}})
rooted.send("notifications/initialized", notify=True)
asked = json.loads(rooted.p.stdout.readline())
check("initialized: the bridge asks for the roots", (asked["method"], "id" in asked), ("roots/list", True))
rooted.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": asked["id"], "result": {"roots": [{"uri": "file://" + os.path.join(work, "proj")}]}}) + "\n")
rooted.p.stdin.flush()
text, err = rooted.tool("kiri_read", path="r.txt")
check("a relative path is the root's", (err, "in the project" in text, f"No shared kiri session for {os.path.join(work, 'proj')}" in text), (False, True, True))
rooted.close()
unasked = Client("--kiri", KIRI)
unasked.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
unasked.send("notifications/initialized", notify=True)
check("no roots offered: nothing asked", unasked.send("ping"), {"jsonrpc": "2.0", "id": 2, "result": {}})
unasked.close()

# ---- 0c. the hunks of kiri_commit, on their own --------------------------
# Two hunks that only removed lines can be found at the same place. Sorting
# them by place compared the hunks (dicts) and failed with a TypeError after
# the edit had gone in, so the edit went unrecorded (#156).
import importlib.util
_spec = importlib.util.spec_from_file_location("kiri_mcp_alone", BRIDGE)
_mod = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_mod)
_b = object.__new__(_mod.Bridge)
_base = ["x", "D1", "D2", "y"]
_h1, _h2 = _mod.Bridge._hunk(_base, 1, ["D1"], []), _mod.Bridge._hunk(_base, 2, ["D2"], [])
check("two removals at one place: both found there", _b._locate(["x", "y"], [_h1, _h2]), [(1, 1), (1, 1)])
check("two removals at one place: anchored", [h["old"] for h in _b._anchor(["x", "y"], [_h1, _h2])[0]], [["D1"], ["D2"]])
_b.mine = {"f": [_h1, _h2]}
_b._remember("f", "x\ny", "x\nz")
check("two removals at one place: an edit next to them joins them", [(h["old"], h["new"]) for h in _b.mine["f"]], [(["D1", "D2", "y"], ["z"])])

# ---- 1. the protocol, and every tool, with a private editor -------------
c = Client("--embed", KIRI)
r = c.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
check("initialize", (r["result"]["protocolVersion"], r["result"]["serverInfo"]["name"], "tools" in r["result"]["capabilities"]), ("2025-06-18", "kiri", True))
check("initialized is a notification", c.send("notifications/initialized", notify=True), None)
check("ping", c.send("ping")["result"], {})
tools = c.send("tools/list")["result"]["tools"]
check("tools/list", [t["name"] for t in tools], ["kiri_list_buffers", "kiri_read", "kiri_replace", "kiri_substitute", "kiri_edit", "kiri_insert", "kiri_search", "kiri_write", "kiri_save", "kiri_commit", "kiri_agents", "kiri_fog", "kiri_wait_changes", "kiri_help", "kiri_sketch", "kiri_lookouts", "kiri_diagnostics", "kiri_lsp"])
check("every tool has a schema", all(t["inputSchema"]["type"] == "object" and t["description"] for t in tools), True)
check("unknown method", c.send("nope")["error"]["code"], -32601)
check("unknown tool", c.send("tools/call", {"name": "rm", "arguments": {}})["error"]["code"], -32602)
check("kiri_lookouts: none in a private editor", c.tool("kiri_lookouts")[0], "no lookouts: this editor is private to you (--embed)")

# kiri_sketch (#261): the person's drawings in .kiri/sketch/, as pictures.
check("kiri_sketch: none yet", c.tool("kiri_sketch"), ("no sketch yet in .kiri/sketch/: the person draws with :Draw in kiri (or "
                                                     "kiri-hub draw), and saves with Cmd-S in kiri-draw", False))
os.makedirs(os.path.join(".kiri", "sketch"))
for i, (name, data) in enumerate([("draw-1.png", b"\x89PNG one"), ("draw-2.png", b"\x89PNG two"), ("notes.txt", b"x")]):
    p = os.path.join(".kiri", "sketch", name)
    open(p, "wb").write(data)
    os.utime(p, (1_800_000_000 + i, 1_800_000_000 + i))
def sketch(**args):
    r = c.send("tools/call", {"name": "kiri_sketch", "arguments": args})["result"]
    return r["content"][0]["text"].splitlines(), [(x["type"], x["mimeType"], base64.b64decode(x["data"])) for x in r["content"][1:]], r["isError"]
text, pics, err = sketch()
check("kiri_sketch: the latest, the others named", (text[0].startswith("draw-2.png (drawn "), text[0].endswith("): .kiri/sketch/draw-2.png"), text[-1], pics, err),
      (True, True, "older (1), newest first: draw-1.png", [("image", "image/png", b"\x89PNG two")], False))
check("kiri_sketch: one by name", sketch(name="draw-1.png")[1], [("image", "image/png", b"\x89PNG one")])
check("kiri_sketch: the latest two", [p[2] for p in sketch(count=2)[1]], [b"\x89PNG two", b"\x89PNG one"])
check("kiri_sketch: no such sketch", (sketch(name="../a.py")[2], sketch(name="nope.png")[0][0]),
      (True, "no sketch nope.png in .kiri/sketch/: there are draw-2.png, draw-1.png"))
shutil.rmtree(".kiri")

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
# Written outside while kiri holds no changes (`git switch`, a pull): kiri
# reads it again before it answers, and says so once (#234).
saved = open("a.py").read()
open("a.py", "w").write(saved.replace("math", "math, on another branch"))
text, err = c.tool("kiri_read", path="a.py", start_line=1, end_line=1)
check("a file changed outside with no changes in kiri: read again, and said",
      (err, text.splitlines()[0], "changed on disk outside kiri (1 line) and was read again" in text),
      (False, '     1\t"""math, on another branch"""', True))
check("said once", "outside kiri" in c.tool("kiri_read", path="a.py", start_line=1, end_line=1)[0], False)
open("a.py", "w").write(saved)
check("and back", c.tool("kiri_read", path="a.py", start_line=1, end_line=1)[0].splitlines()[0], '     1\t"""math"""')
# Written outside while kiri holds changes not saved (a formatter in the
# shell): kept, not written over, and said so (#231, #234); `force` writes.
c.tool("kiri_replace", path="a.py", old_text="math", new_text="maths")
open("a.py", "w").write("# formatted outside\n")
text, err = c.tool("kiri_replace", path="a.py", old_text="maths", new_text="mathematics", save=True)
check("save over a file changed outside: refused, the edit in",
      (err, "changed on disk since kiri read it" in text and "Do not write files with the shell" in text,
       "kiri holds changes to it that are not saved" in text, open("a.py").read()),
      (True, True, True, "# formatted outside\n"))
check("kiri_save too", c.tool("kiri_save", path="a.py")[1], True)
check("kiri_save with force", (c.tool("kiri_save", path="a.py", force=True)[1], open("a.py").read().startswith('"""mathematics"""')), (False, True))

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
# Writing a whole file: only one whose whole content the caller has seen, at
# the version it says it read.
check("write a new file", (c.tool("kiri_write", path="w.txt", content="one\ntwo\n", save=True)[1], open("w.txt").read()), (False, "one\ntwo\n"))
text, err = c.tool("kiri_write", path="m.py", content="x\n")
check("write without reading first", ("read the whole file with kiri_read first" in text, err), (True, True))
c.tool("kiri_read", path="m.py", start_line=1, end_line=2)
check("a partial read is not enough", c.tool("kiri_write", path="m.py", content="x\n")[1], True)
c.tool("kiri_read", path="m.py")
text, err = c.tool("kiri_write", path="m.py", content="x\n")
check("a write without the version read is refused", ("pass in `version`" in text, err), (True, True))
v = version(c.tool("kiri_replace", path="m.py", old_text="return x * 3", new_text="return x * 33")[0])
check("own edits keep the right to write", c.tool("kiri_write", path="m.py", content="# all new\n", version=v, save=True)[1], False)
check("written", open("m.py").read(), "# all new\n")
check("edit and save at once", (c.tool("kiri_edit", path="m.py", start_line=1, end_line=1, new_text="# M", expect="# all new", save=True)[1], open("m.py").read()), (False, "# M\n"))
# Subagents of one Claude Code share one bridge: one's whole read must not
# let another write over what the first one changed since.
v = version(c.tool("kiri_read", path="m.py")[0])   # A and B both read it
c.tool("kiri_replace", path="m.py", old_text="# M", new_text="# M by A")   # A edits: the bridge has seen the whole file since
text, err = c.tool("kiri_write", path="m.py", content="# by B\n", version=v)   # B writes from its own read
check("a write from an older read is refused through the same bridge too", ("changed after you last read it" in text, err, c.tool("kiri_read", path="m.py")[0].splitlines()[0]), (True, True, "     1\t# M by A"))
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
# The language servers (#143): a build without them says so. With them, a
# private kiri turns 'lsp' on itself; the server is the tests' own.
text, err = c.tool("kiri_diagnostics", wait_seconds=0)
c.close()
if "not in this build" in text:
    check("lsp: not in this build", err, True)
    print("(kiri is built without lsp: the language server tools are not tried)")
else:
    fake = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "tests", "fake_lsp.py")
    rc = os.path.join(work, "lsp.rc")
    open(rc, "w").write(f"set lspservers=rust:{sys.executable}\\ {fake}\n")
    # --embed reads no kirirc: `-u` gives it one.
    wrap = os.path.join(work, "kiri-u")
    open(wrap, "w").write(f"#!/bin/sh\nexec '{KIRI}' -u '{rc}' \"$@\"\n")
    os.chmod(wrap, 0o755)
    os.makedirs("lsp/.git")
    open("lsp/a.rs", "w").write("fn target() {}\nfn main() { target(); BROKEN }\n")
    a = os.path.realpath("lsp/a.rs")
    l = Client("--embed", wrap)
    l.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
    text, err = l.tool("kiri_diagnostics", path="lsp/a.rs")
    check("lsp: diagnostics", (err, text.splitlines()), (False, ["1 problem in lsp/a.rs", f"{a}:2:23: error: broken here second line [fake]"]))
    text, err = l.tool("kiri_lsp", path="lsp/a.rs", line=2, symbol="target", what="references")
    check("lsp: references", (err, text.splitlines()), (False, ["references of `target`:", f"{a}:1:4: fn target() {{}}", f"{a}:2:13: fn main() {{ target(); BROKEN }}"]))
    check("lsp: definition", l.tool("kiri_lsp", path="lsp/a.rs", line=2, symbol="target")[0].splitlines(), ["definition of `target`:", f"{a}:1:4: fn target() {{}}"])
    check("lsp: none", l.tool("kiri_lsp", path="lsp/a.rs", line=2, symbol="BROKEN")[0], "no definition found for `BROKEN`")
    check("lsp: hover", l.tool("kiri_lsp", path="lsp/a.rs", line=1, symbol="target", what="hover")[0].splitlines()[:3], ["```rust", "fn target", "```"])
    check("lsp: a name not on the line", l.tool("kiri_lsp", path="lsp/a.rs", line=1, symbol="main")[1], True)
    l.close()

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
check("found the session", json.loads(found.stdout.readline())["result"]["content"][0]["text"].splitlines()[-2:],
      [f"on screen: {os.path.realpath('s.py')}", f"session: shared (socket {os.path.join(os.path.realpath(work), 'k.sock')})"])
found.stdin.close(); found.wait(timeout=5)
# KIRI_SOCKET (#108) comes before the search: here from a directory no
# session works in, and with no word of a private kiri.
def session_of(cwd, given):
    p = subprocess.Popen([sys.executable, BRIDGE, "--kiri", "/nonexistent"], cwd=cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                         env=dict(os.environ, KIRI_SOCKET=given))
    p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "kiri_list_buffers", "arguments": {}}}) + "\n"); p.stdin.flush()
    text = json.loads(p.stdout.readline())["result"]["content"][0]["text"]
    p.stdin.close(); p.wait(timeout=5)
    return text.splitlines()[-1]
check("KIRI_SOCKET first", session_of("/", os.path.join(work, "k.sock")), f"session: shared (socket {os.path.join(work, 'k.sock')})")
# A socket left by a kiri that died (nobody answers): looked for by directory.
dead = socket.socket(socket.AF_UNIX); dead.bind("dead.sock"); dead.close()
check("a dead KIRI_SOCKET is passed over", session_of("sub", os.path.join(work, "dead.sock")), f"session: shared (socket {os.path.join(os.path.realpath(work), 'k.sock')})")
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
# A wait that sees nothing, then another: told too (the bridge read nothing
# more after a timeout on the socket, and fell over at the next wait).
check("B waits in vain", b.tool("kiri_wait_changes", timeout_seconds=0.3), ("nothing changed in 0.3 seconds", False))
t = threading.Thread(target=lambda: got.update(wait=b.tool("kiri_wait_changes", timeout_seconds=5)))
t.start(); time.sleep(0.3)
a.tool("kiri_replace", path="s.py", old_text="alpha = 10", new_text="alpha = 11")
t.join(timeout=6)
check("B is told after waiting in vain", got.get("wait"), (f"changed: {os.path.realpath('s.py')}", False))
a.tool("kiri_replace", path="s.py", old_text="alpha = 11", new_text="alpha = 10")
check("B goes on", b.tool("kiri_read", path="s.py", start_line=1, end_line=1)[0].splitlines()[0], "     1\talpha = 10")
check("B's watch is not one more agent", a.tool("kiri_agents")[0].splitlines()[0], "2 agent(s) connected now:")
check("B replaces another line", b.tool("kiri_replace", path="s.py", old_text="gamma = 3", new_text="gamma = 30")[1], False)
# The same line: the second one learns what it holds now, and goes on.
check("A edits line 2", a.tool("kiri_edit", path="s.py", start_line=2, end_line=2, new_text="beta = 20", expect="beta = 2")[1], False)
text, err = b.tool("kiri_edit", path="s.py", start_line=2, end_line=2, new_text="beta = 200", expect="beta = 2")
check("B's edit of line 2 is refused", ("     2\tbeta = 20" in text, err), (True, True))
check("B retries on what is there", b.tool("kiri_edit", path="s.py", start_line=2, end_line=2, new_text="beta = 200", expect="beta = 20")[1], False)
# A file that is not on screen; the screen stays where it was.
check("A makes another file", a.tool("kiri_insert", path="other.txt", line=1, text="hello")[1], False)
v = version(a.tool("kiri_read", path="s.py")[0]); b.tool("kiri_replace", path="s.py", old_text="gamma = 30", new_text="gamma = 31")
text, err = a.tool("kiri_write", path="s.py", content="wiped\n", version=v)
check("a write after someone else's change is refused", ("changed after you last read it" in text, err), (True, True))
b.tool("kiri_replace", path="s.py", old_text="gamma = 31", new_text="gamma = 30")
check("the screen still shows s.py", a.tool("kiri_list_buffers")[0].splitlines()[-2], f"on screen: {os.path.realpath('s.py')}")
a.tool("kiri_save", path="s.py"); a.tool("kiri_save", path="other.txt")
check("the session's file", open("s.py").read(), "alpha = 10\nbeta = 200\ngamma = 30\n")
check("the other file", open("other.txt").read(), "hello\n")
# A lookout's bridge (#102, KIRI_ROLE=lookout as the plugin's gets it): the
# tools that read and kiri_report; kiri refuses its writes anyway.
g = Client("--socket", "k.sock", env=dict(os.environ, KIRI_ROLE="lookout"))
r = g.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
check("lookout: told it is one", "You are a lookout" in r["result"]["instructions"], True)
check("lookout: its tools", sorted(t["name"] for t in g.send("tools/list")["result"]["tools"]),
      ["kiri_agents", "kiri_diagnostics", "kiri_help", "kiri_list_buffers", "kiri_lookouts", "kiri_lsp", "kiri_read", "kiri_report", "kiri_search", "kiri_wait_changes"])
check("lookout: no kiri_report for an agent", "kiri_report" in [t["name"] for t in a.send("tools/list")["result"]["tools"]], False)
check("lookout: reads", g.tool("kiri_read", path="s.py")[0].splitlines()[0], "     1\talpha = 10")
check("kiri_lookouts: a lookout that found nothing yet", a.tool("kiri_lookouts")[0], f"lookout-{g.p.pid}: no problems")
check("lookout: cannot replace", g.send("tools/call", {"name": "kiri_replace", "arguments": {}})["error"]["code"], -32602)
text, err = g.tool("kiri_report", items=[{"path": os.path.realpath("s.py"), "line": 2, "severity": "warning", "text": "beta is stale"},
                                          {"text": "no file"}])
check("lookout: reports", (text, err), ("reported 2 problems", False))
rows = a.tool("kiri_agents")[0].splitlines()
check("lookout: not an agent, but in the list", (rows[0], [r for r in rows[1:] if "(a lookout)" in r and r.startswith("lookout-")][0].split("\t")[1]),
      ("2 agent(s) connected now:", "2 problems reported (kiri_lookouts reads them)"))
# The agents read what the lookouts found (kiri_lookouts): all of it, or about one file.
text = a.tool("kiri_lookouts")[0].splitlines()
check("kiri_lookouts: all", (text[0], text[1].startswith("  /"), text[1].endswith("/s.py:2: warning: beta is stale"), text[2:]),
      (f"lookout-{g.p.pid}: 2 problems", True, True, ["  -: error: no file"]))
check("kiri_lookouts: one file", b.tool("kiri_lookouts", path="s.py")[0].splitlines(), [f"lookout-{g.p.pid}: 1 problem in s.py", text[1]])
check("kiri_lookouts: nothing about this file", a.tool("kiri_lookouts", path="other.txt")[0], f"lookout-{g.p.pid}: no problems in other.txt")
obs = socket.socket(socket.AF_UNIX); obs.connect("k.sock")
obs_r, obs_w = obs.makefile("r", encoding="utf-8"), obs.makefile("w", encoding="utf-8")
obs_w.write(json.dumps({"id": 1, "method": "hello", "params": {"name": "o", "role": "viewer"}}) + "\n")
obs_w.write(json.dumps({"id": 2, "method": "agents"}) + "\n"); obs_w.flush()
obs_r.readline()
lookouts = [x for x in json.loads(obs_r.readline())["result"]["agents"] if x["role"] == "lookout"]
check("lookout: its report, the path from the session's directory", [x["report"] for x in lookouts],
      [[{"path": "s.py", "line": 2, "col": None, "severity": "warning", "text": "beta is stale"},
        {"path": None, "line": None, "col": None, "severity": "error", "text": "no file"}]])
obs.shutdown(socket.SHUT_RDWR)
g.close()
# `ghost`, the lookout's name of before #188, is still one.
lonely = subprocess.run([sys.executable, BRIDGE, "--role", "ghost"], cwd="/", capture_output=True, text=True,
                        env={k: v for k, v in os.environ.items() if k != "KIRI_SOCKET"},
                        input=json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "kiri_list_buffers", "arguments": {}}}) + "\n")
check("lookout: no kiri of its own", "a lookout looks at a shared kiri" in lonely.stdout, True)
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
git("init", "-q", "-b", "main"); git("add", "f.py"); git("commit", "-q", "-m", "start")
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
# A new script, executable on the disk: so in git too, as `git add` does;
# and a file made executable since HEAD.
a.tool("kiri_write", path="run.sh", content="echo hi\n", save=True)
os.chmod("run.sh", 0o755)
os.chmod("f.py", 0o755)
# B adds a line right under one that A changes and has not committed.
a.tool("kiri_replace", path="f.py", old_text="x = 2", new_text="x = 20")
b.tool("kiri_insert", path="f.py", line=7, text="    x += 1")
text, err = a.tool("kiri_commit", message="A: one and two")
check("A commits", (text.startswith("committed ") and "f.py, notes.txt" in text, err), (True, False))
check("A's commit has A's changes only", git("show", "HEAD:f.py"), SRC.replace("return 1", "return 10").replace("x = 2", "x = 20"))
check("A's commit has the new file", git("show", "HEAD:notes.txt"), "by A\n")
check("a new file's mode is the disk's", [l.split()[0] for l in git("ls-tree", "HEAD", "--", "f.py", "notes.txt", "run.sh").splitlines()], ["100755", "100644", "100755"])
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
check("B rewrites the whole file", b.tool("kiri_write", path="f.py", content=body.replace("return 30", "return 31") + "\n", version=version(whole))[1], False)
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
# Files deleted in a commit (`remove`): only as HEAD has them, on disk and
# in the editor; nothing is committed otherwise.
for n in ("old.txt", "busy.txt"):
    open(n, "w").write(n + "\n")
git("add", "old.txt", "busy.txt"); git("commit", "-q", "-m", "two files")
open("busy.txt", "a").write("someone's change\n")
text, err = a.tool("kiri_commit", message="A: rm", remove=["old.txt", "busy.txt"])
check("a file changed on disk is not removed", ("not as HEAD has it" in text, err, os.path.exists("old.txt"), git("log", "--format=%s", "-1").strip()),
      (True, True, True, "two files"))
b.tool("kiri_replace", path="busy.txt", old_text="busy.txt", new_text="busy")
check("a file changed in the editor is not removed", "unsaved changes in the editor" in a.tool("kiri_commit", message="x", remove=["busy.txt"])[0], True)
b.tool("kiri_replace", path="busy.txt", old_text="busy\n", new_text="busy.txt\n", save=True)
a.tool("kiri_replace", path="cases.py", old_text="'x'", new_text="'y'")
text, err = a.tool("kiri_commit", message="A: rm", remove=["old.txt"])
check("removed, with A's change", (err, "cases.py, old.txt (removed)" in text, os.path.exists("old.txt"), git("ls-tree", "--name-only", "HEAD", "--", "old.txt"),
                                  "'y'" in git("show", "HEAD:cases.py")), (False, True, False, "", True))
check("the index follows", git("status", "--porcelain", "--untracked-files=no"), " M busy.txt\n")
check("removing what is gone already: nothing to commit", "nothing to commit" in a.tool("kiri_commit", message="x", remove=["old.txt"])[0], True)
git("checkout", "--", "busy.txt")
# The pull request's draft lives in the git directory (#123): written with
# kiri, never committed, and no hindrance to the commit (#177).
draft = os.path.join(".git", "kiri", "pr", "x.md")
os.makedirs(os.path.dirname(draft), exist_ok=True)
open(draft, "w").write("draft\n")
check("the draft is written", a.tool("kiri_replace", path=draft, old_text="draft", new_text="draft, edited", save=True)[1], False)
check("the draft alone: nothing to commit", "nothing to commit" in a.tool("kiri_commit", message="x")[0], True)
a.tool("kiri_replace", path=draft, old_text="edited", new_text="edited again", save=True)
a.tool("kiri_replace", path="cases.py", old_text="'b'", new_text="'B'")
text, err = a.tool("kiri_commit", message="A: B")
check("the draft is no hindrance", (err, "cases.py" in text, git("show", "--name-only", "--format=", "HEAD").split()), (False, True, ["cases.py"]))
check("the draft is on disk", open(draft).read(), "draft, edited again\n")
# Files git ignores and HEAD does not have (#230): never committed, and
# forgotten; one that HEAD has is committed as git would.
open(".gitignore", "w").write("secret/\n")
os.makedirs("secret", exist_ok=True)
open("secret/a.md", "w").write("one\n")
open("secret/kept.md", "w").write("kept\n")
git("add", ".gitignore"); git("add", "-f", "secret/kept.md"); git("commit", "-q", "-m", "ignore")
a.tool("kiri_replace", path="secret/a.md", old_text="one", new_text="one, edited", save=True)
text, err = a.tool("kiri_commit", message="x")
check("an ignored file alone: nothing is committed", (err, "git ignores secret/a.md" in text, git("log", "-1", "--format=%s")), (True, True, "ignore\n"))
check("its change is forgotten", "nothing to commit" in a.tool("kiri_commit", message="x")[0], True)
a.tool("kiri_replace", path="secret/a.md", old_text="edited", new_text="edited again", save=True)
a.tool("kiri_replace", path="secret/kept.md", old_text="kept", new_text="kept, edited", save=True)
a.tool("kiri_replace", path="cases.py", old_text="'B'", new_text="'b'", save=True)
text, err = a.tool("kiri_commit", message="A: b")
check("the ignored file is left out, and said",
      (err, "ignored by git and not in HEAD: secret/a.md" in text, sorted(git("show", "--name-only", "--format=", "HEAD").split())),
      (False, True, ["cases.py", "secret/kept.md"]))
check("and stays on disk", open("secret/a.md").read(), "one, edited again\n")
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
# CR LF in what an edit puts in: kiri keeps LF, and so does what is noted
# for the commit. A CR left in the noted lines made the next edit of them
# look like one on someone else's change, refused for good (#205).
open("cr.py", "w").write("a\nb\nc\nd\ne\nf\ng\n")
git("add", "cr.py"); git("commit", "-q", "-m", "cr")
a.tool("kiri_replace", path="cr.py", old_text="b\n", new_text="b\nx = '\r\n'\ny\n")
a.tool("kiri_substitute", path="cr.py", pattern="^d\n", replacement="d\nz\r\nw\r\n")
a.tool("kiri_edit", path="cr.py", start_line=10, end_line=10, expect="e", new_text="e\r\nv\r\nu")
a.tool("kiri_insert", path="cr.py", line=2, text="t\r\ns\r")
a.tool("kiri_replace", path="cr.py", edits=[{"old_text": "y\n", "new_text": ""}, {"old_text": "w\n", "new_text": ""}, {"old_text": "v\n", "new_text": ""}, {"old_text": "s\n", "new_text": ""}])
text, err = a.tool("kiri_commit", message="A: cr", paths=["cr.py"])
check("CR LF put in: the change is committed", (err, git("show", "HEAD:cr.py")), (False, "a\nt\nb\nx = '\n'\nc\nd\nz\ne\nu\nf\ng\n"))
check("CR LF put in: nothing more to commit", "no changes" in a.tool("kiri_commit", message="x", paths=["cr.py"])[0], True)
# Only some files; a file outside any repository.
a.tool("kiri_insert", path="notes.txt", line=2, text="more"); a.tool("kiri_replace", path="f.py", old_text="return 10", new_text="return 11")
text, err = a.tool("kiri_commit", message="A: notes", paths=["notes.txt"])
check("commit one file of two; the answer names the change of yours left out (#216)",
      (err, "f.py" in text.partition("Not committed, not being in `paths`: your changes to ")[2]), (False, True))
check("the other is still to commit", (git("show", "--format=", "--name-only", "HEAD").split(), a.tool("kiri_commit", message="A: eleven")[1]), (["notes.txt"], False))
# A and B change one place in turn, each on the other's uncommitted change:
# neither can go first. After waiting twice for the same thing, the answer
# says that waiting may not help, and who else is in the file (#206).
open("d.py", "w").write("p\nq\nr\n")
git("add", "d.py"); git("commit", "-q", "-m", "d")
a.tool("kiri_replace", path="d.py", old_text="q\n", new_text="qA\nx\n")
b.tool("kiri_replace", path="d.py", old_text="x\n", new_text="xB\n")
a.tool("kiri_replace", path="d.py", old_text="xB\n", new_text="xBA\n")
text, err = a.tool("kiri_commit", message="A: d", wait_seconds=0.3)
check("deadlock, first wait: wait for their commit", ("not committed yet" in text, "wait_seconds` (60" in text, "may not help" in text, err), (True, True, False, True))
text, err = a.tool("kiri_commit", message="A: d", wait_seconds=0.3)
check("deadlock, the same after waiting again: waiting may not help", ("may not help" in text, "all but d.py" in text, err), (True, True, True))
check("deadlock: the other agent in the file is named", re.search(r"In these files now: (agent-\d+)\.", text) is not None, True)
text, err = b.tool("kiri_commit", message="B: d")
check("deadlock: B is refused too, without waiting the plain answer", ("not committed yet" in text, "may not help" in text, err), (True, False, True))
# Committing the other files first (`paths`) does not forget what a wait was
# refused for: the next wait for it says that waiting may not help (#216;
# marshmallow, run 2 of #213).
open("d2.py", "w").write("p\nq\nr\n"); open("e.py", "w").write("e\nf\n")
git("add", "d2.py", "e.py"); git("commit", "-q", "-m", "d2 e")
b.tool("kiri_replace", path="d2.py", old_text="q\n", new_text="qB\n")
a.tool("kiri_replace", path="d2.py", old_text="qB\n", new_text="qBA\n")
a.tool("kiri_replace", path="e.py", old_text="e\n", new_text="eA\n")
text, err = a.tool("kiri_commit", message="A: d2 e", paths=["d2.py", "e.py"], wait_seconds=0.3)
check("the rest first: the first wait is refused with the plain answer", (err, "d2.py: your change" in text, "may not help" in text), (True, True, False))
text, err = a.tool("kiri_commit", message="A: e", paths=["e.py"])
check("the rest first: committed, naming what of yours is left",
      (err, "d2.py" in text.partition("Not committed, not being in `paths`: your changes to ")[2]), (False, True))
text, err = a.tool("kiri_commit", message="A: d2", paths=["d2.py"], wait_seconds=0.3)
check("the rest first: the next wait says that waiting may not help", ("may not help" in text, "all but d2.py" in text, err), (True, True, True))
# Stubbed functions all alike, B's long uncommitted work above, and B's
# change right next to A's: A's change goes where it was made, not to the
# like place nearest its line number in the editor (#217; E6 of #213).
open("s.py", "w").write("".join(f'def f{i}():\n    """{i}"""\n    pass\n\n' for i in range(1, 6)))
git("add", "s.py"); git("commit", "-q", "-m", "s")
b.tool("kiri_replace", path="s.py", edits=[{"old_text": '"""1"""\n    pass', "new_text": '"""1"""\n' + "".join(f"    x{j} = {j}\n" for j in range(30)) + "    return x0"},
                                         {"old_text": '"""3"""', "new_text": '"""3, B"""'}])
a.tool("kiri_replace", path="s.py", old_text='"""3, B"""\n    pass', new_text='"""3, B"""\n    return 3')
text, err = a.tool("kiri_commit", message="A: f3", paths=["s.py"])
check("next to another's uncommitted change, among like places: committed where it was made",
      (err, git("show", "HEAD:s.py").split("def f3():\n")[1].split("\n\n")[0]), (False, '    """3"""\n    return 3'))
text, err = b.tool("kiri_commit", message="B: s", paths=["s.py"])
check("among like places: then B's changes go in, all where they were made", (err, git("show", "HEAD:s.py") == open("s.py").read()), (False, True))
# A adds a method, B the same one above it, A changes its own, B takes A's
# out as a duplicate (#219; E6 of #213): A's change is undone for A, and
# B's takes out lines nobody keeps. B is refused, and told so: no commit
# makes it, unless the person does.
open("ex.py", "w").write("class E(Exception):\n    def __init__(self, message):\n        super().__init__(message)\n\n\ndef other():\n    return 0\n")
git("add", "ex.py"); git("commit", "-q", "-m", "ex")
method = "        super().__init__(message)\n\n    def messages(self):\n        return [self.m]\n"
a.tool("kiri_replace", path="ex.py", old_text="        super().__init__(message)\n", new_text=method)
b.tool("kiri_replace", path="ex.py", old_text="        super().__init__(message)\n", new_text=method)
a.tool("kiri_replace", path="ex.py", old_text="        return [self.m]\n\n\ndef other", new_text="        return [self.m, 1]\n\n\ndef other")
b.tool("kiri_replace", path="ex.py", old_text="        return [self.m]\n\n    def messages(self):\n        return [self.m, 1]\n", new_text="        return [self.m]\n")
text, err = a.tool("kiri_commit", message="A: ex", paths=["ex.py"])
check("the duplicate taken out: undone for A", ("were undone in the editor" in text, err), (True, True))
text, err = b.tool("kiri_commit", message="B: ex", paths=["ex.py"])
check("B is refused, and told that the lines it took out are gone (#219)",
      (err, "not committed yet" in text, "ex.py near line" in text, "not in the editor any more" in text, '("def messages(self):")' in text,
       "all but ex.py" in text, "wait_seconds` (60" in text), (True, True, True, True, True, True, True))
check("HEAD did not move", git("log", "--format=%s", "-1").strip(), "ex")
a.close(); b.close()
# With a remote (#141, #145): every agent's commits go on the branch checked
# out (on main, a new one made there first), pushed, with one draft pull
# request; HEAD and the index move with them, the working tree's files do
# not. A stand-in `gh` records what it is asked.
remote3 = os.path.join(work, "remote3.git")
subprocess.run(["git", "init", "-q", "--bare", "-b", "main", remote3])
git("remote", "add", "origin", remote3); git("push", "-q", "origin", "HEAD:refs/heads/main"); git("fetch", "-q", "origin")
git("remote", "set-head", "origin", "main")
GH3 = os.path.join(work, "gh3")
os.mkdir(GH3)
open(os.path.join(GH3, "gh"), "w").write(f"""#!{sys.executable}
import json, os, sys
a = sys.argv[1:]
log = {os.path.join(work, 'gh3.log')!r}
body = open(a[a.index("--body-file") + 1]).read() if "--body-file" in a else None
open(log, "a").write(json.dumps({{"args": a, "body": body}}) + "\\n")
prs = log + ".prs"   # branch -> [url, state]
have = json.load(open(prs)) if os.path.exists(prs) else {{}}
if a[:2] == ["pr", "view"]:
    if a[2] not in have: sys.exit(1)
    print(json.dumps({{"url": have[a[2]][0], "state": have[a[2]][1]}}))
if a[:2] == ["pr", "create"]:
    url = "https://github.com/example/repo/pull/%d" % (9 + len(have))
    have[a[a.index("--head") + 1]] = [url, "OPEN"]
    json.dump(have, open(prs, "w")); print(url)
""")
os.chmod(os.path.join(GH3, "gh"), 0o755)
os.environ["PATH"] = GH3 + os.pathsep + os.environ["PATH"]
def gh3():
    return [json.loads(l) for l in open(os.path.join(work, "gh3.log"))]
head0 = git("rev-parse", "HEAD")
p, q = Client("--socket", "k.sock", "--name", "p"), Client("--socket", "k.sock", "--name", "q")
p.tool("kiri_replace", path="g.py", old_text="return 2", new_text="return 22")
q.tool("kiri_replace", path="g.py", old_text="def h():", new_text="def h():  # q")
g0 = git("show", "HEAD:g.py")
text, err = p.tool("kiri_commit", message="P: twenty-two\n\nWhy P did it.", body="P's part. Closes #1.")
branch = git("branch", "--show-current").strip()
check("a commit on a new branch, checked out", (err, f"on {branch} and pushed it; HEAD is on it" in text, "Opened the shared draft pull request https://github.com/example/repo/pull/9" in text, branch.startswith("kiri/")), (False, True, True, True))
tip = git("ls-remote", remote3, f"refs/heads/{branch}").split()[0]
check("on the base, with P's change only", (git("rev-parse", f"{tip}^").strip(), git("show", f"{tip}:g.py")), (head0.strip(), g0.replace("return 2\n", "return 22\n")))
check("HEAD and the index are on it", (git("rev-parse", "HEAD").strip(), git("diff", "--cached", "--name-only"), git("rev-parse", "--abbrev-ref", "@{upstream}").strip()), (tip, "", f"origin/{branch}"))
check("only Q's change is left in the working tree", [l for l in git("diff").splitlines() if l[:1] in "+-" and l[:3] not in ("+++", "---")], ["-def h():", "+def h():  # q"])
create = [c for c in gh3() if c["args"][:2] == ["pr", "create"]]
check("one draft pull request, with P's part", (len(create), create[0]["args"][2], "### p: P: twenty-two\n\nP's part. Closes #1." in create[0]["body"]), (1, "--draft", True))
text, err = q.tool("kiri_commit", message="Q: a note on h")
tip2 = git("ls-remote", remote3, f"refs/heads/{branch}").split()[0]
check("Q's commit goes on the same branch, on P's", (err, git("rev-parse", f"{tip2}^").strip(), "The shared pull request https://github.com/example/repo/pull/9 has your part" in text, git("rev-parse", "HEAD").strip()), (False, tip, True, tip2))
check("nothing left to commit", git("status", "--porcelain", "--untracked-files=no"), "")
check("Q's commit has Q's change only", [l for l in git("show", "--format=", tip2).splitlines() if l[:1] in "+-" and l[:3] not in ("+++", "---")], ["-def h():", "+def h():  # q"])
edit = [c for c in gh3() if c["args"][:2] == ["pr", "edit"]][-1]
check("the description has both parts", ("### p: P: twenty-two" in edit["body"], "### q: Q: a note on h\n\n(no more said)" in edit["body"], len([c for c in gh3() if c["args"][:2] == ["pr", "create"]])), (True, True, 1))
# The description open in kiri, with a change not saved (#235): a part goes
# in through kiri, so the buffer, the disk and the pull request agree.
desc = os.path.join(".git", "kiri", "pr", branch.replace("/", "%") + ".md")
p.tool("kiri_replace", path=desc, old_text="### q: Q: a note on h", new_text="P's note, not saved yet.\n\n### q: Q: a note on h")
q.tool("kiri_insert", path="q2.txt", line=1, text="q two")
text, err = q.tool("kiri_commit", message="Q: two", body="Q's second part.")
held = p.tool("kiri_read", path=desc)[0]
edit = [c for c in gh3() if c["args"][:2] == ["pr", "edit"]][-1]
check("the description in kiri: the part goes in there and is saved",
      (err, "### q: Q: two\n\nQ's second part." in open(desc).read(), "P's note, not saved yet." in open(desc).read(),
       "Q: two" in held, any("unsaved" in l for l in p.tool("kiri_list_buffers")[0].splitlines() if "kiri/pr/" in l),
       edit["body"] == open(desc).read()),
      (False, True, True, True, False, True))
tip2 = git("ls-remote", remote3, f"refs/heads/{branch}").split()[0]
prs = json.load(open(os.path.join(work, "gh3.log.prs")))
prs[branch][1] = "MERGED"
json.dump(prs, open(os.path.join(work, "gh3.log.prs"), "w"))
subprocess.run(["git", "-C", remote3, "update-ref", "refs/heads/main", tip2])   # as GitHub merges it
p.tool("kiri_replace", path="g.py", old_text="return 22", new_text="return 23")
text, err = p.tool("kiri_commit", message="P: twenty-three")
branch2 = git("branch", "--show-current").strip()
check("once it is merged, a new branch and pull request", (err, "pull/10" in text, branch2 != branch, git("ls-remote", remote3, f"refs/heads/{branch2}") != ""), (False, True, True, True))
check("from main as merged, and the merged branch is gone here", (git("rev-parse", "HEAD^").strip(), git("rev-parse", "main").strip(), git("branch", "--list", branch), "was merged; on main" in text), (tip2, tip2, "", True))
# The repository's own rules (#201): .kiri/git.json and its pull request
# template.
def merged(b):
    prs = json.load(open(os.path.join(work, "gh3.log.prs")))
    prs[b][1] = "MERGED"
    json.dump(prs, open(os.path.join(work, "gh3.log.prs"), "w"))
    subprocess.run(["git", "-C", remote3, "update-ref", "refs/heads/main", git("ls-remote", remote3, f"refs/heads/{b}").split()[0]])
merged(branch2)
os.makedirs(".kiri", exist_ok=True); os.makedirs(".github", exist_ok=True)
json.dump({"branch": "feature/{agent}-{date}", "pr": {"draft": False, "title": "{agent}: {day}"}}, open(".kiri/git.json", "w"))
open(".github/pull_request_template.md", "w").write("## What\n\n## Checks\n")
p.tool("kiri_insert", path="n2.txt", line=1, text="two")
text, err = p.tool("kiri_commit", message="P: n2")
branch3 = git("branch", "--show-current").strip()
create = [c for c in gh3() if c["args"][:2] == ["pr", "create"]][-1]["args"]
body = [c for c in gh3() if c["args"][:2] == ["pr", "create"]][-1]["body"]
check("the repository's branch name, title and template, not a draft",
      (err, branch3.startswith(f"feature/p-{time.strftime('%Y%m%d')}"), "--draft" in create, create[create.index("--title") + 1],
       "## What\n\n## Checks\n\n## Parts\n\n### p: P: n2" in body, "Opened the shared pull request" in text),
      (False, True, False, f"p: {time.strftime('%Y-%m-%d')}", True, True))
merged(branch3)
git("fetch", "-q", "origin"); git("switch", "-q", "main"); git("merge", "-q", "--ff-only", "origin/main")
json.dump({"push": False, "branch": "local/{agent}"}, open(".kiri/git.json", "w"))
creates = len([c for c in gh3() if c["args"][:2] == ["pr", "create"]])
p.tool("kiri_insert", path="n3.txt", line=1, text="three")
text, err = p.tool("kiri_commit", message="P: n3")
check("push false: on a new branch here, nothing pushed and no pull request",
      (err, git("branch", "--show-current").strip(), git("show", "HEAD:n3.txt"), git("ls-remote", remote3, "refs/heads/local/p"),
       len([c for c in gh3() if c["args"][:2] == ["pr", "create"]]), "pushed" in text),
      (False, "local/p", "three\n", "", creates, False))
json.dump({"brnch": "x", "push": "no"}, open(".kiri/git.json", "w"))
head = git("rev-parse", "HEAD")
p.tool("kiri_insert", path="n4.txt", line=1, text="four")
text, err = p.tool("kiri_commit", message="P: n4")
check("a wrong .kiri/git.json: nothing committed, and what is wrong",
      (err, "brnch: not a setting" in text, "push: should be a bool" in text, git("rev-parse", "HEAD")), (True, True, True, head))
shutil.rmtree(".kiri"); shutil.rmtree(".github")
p.close(); q.close()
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
text, err = c.tool("kiri_fog", action="enter")
check("enter", (text.split("\n")[0], err), ("deep fog is on: nothing changed", False))
check("enter tells how to open the fog's pull request (#123)", "kiri_fog_pr.py start`" in text, True)
names = [t["name"] for t in c.send("tools/list")["result"]["tools"]]
check("kiri_commit is not offered in the fog", ("kiri_commit" in names, "kiri_fog" in names), (False, True))
check("who brought the fog is not told again on an edit", "A deep fog is on" in c.tool("kiri_replace", path="d.py", old_text="alpha = 1", new_text="alpha = 10")[0], False)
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
text = b.tool("kiri_fog", action="join")[0]
check("the second only joins, and is told the fog has no pull request", (text.startswith("joined the deep fog: 2 member(s) now"),
      "This fog has no draft pull request yet" in text, "kiri_fog_pr.py start`" in text), (True, True, True))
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
def hook_alone(event, env=None):
    r = subprocess.run([sys.executable, HOOK], input=event if isinstance(event, str) else json.dumps(event), capture_output=True, text=True, env=env)
    return r.returncode, r.stdout, r.stderr
sys.path.insert(0, os.path.dirname(HOOK))
from kiri_hook import GUIDE, TOOLS, clock, log_path, one_line, write_log
GUIDED = GUIDE.format(os.path.join(os.path.realpath(work), "h.sock"), *TOOLS["claude"])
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
    """What the hook printed (it goes into the conversation), then its exit code."""
    claude.stdin.write(json.dumps(ev(name, **kw)) + "\n"); claude.stdin.flush()
    said = []
    while not said or not said[-1].startswith("exit "):
        said.append(claude.stdout.readline().strip())
    return "\n".join(said)
def mine():
    return [(a["state"], a["session_id"], a["cell"], a["connection"]) for a in ask("agents")["agents"] if a.get("agent_pid") == claude.pid]
check("SessionStart: waiting for a prompt, before any bridge; told to use kiri", (hook("SessionStart", source="startup"), mine()),
      (GUIDED + "\nexit 0", [("reply", "s-1", "c2", None)]))
# A session started before kiri (s-0 above): told at its next prompt, once.
check("told at the first prompt that finds kiri", hook("UserPromptSubmit", sid="s-0", prompt="again"), GUIDED + "\nexit 0")
check("and not again", hook("UserPromptSubmit", sid="s-0", prompt="more"), "exit 0")
w = ev("SessionStart", sid="s-9", cwd="/")
given = dict(os.environ, KIRI_SOCKET=os.path.join(work, "h.sock"))
check("KIRI_SOCKET first", hook_alone(w, env=given)[:2], (0, GUIDE.format(os.path.join(work, "h.sock"), *TOOLS["claude"]) + "\n"))
hook_alone(dict(w, hook_event_name="SessionEnd"), env=given)   # run under a real Claude Code, the state went to its pid
check("elsewhere, nothing", hook_alone(w), (0, "", ""))
check("a dead KIRI_SOCKET: nothing", hook_alone(w, env=dict(os.environ, KIRI_SOCKET=os.path.join(work, "dead.sock"))), (0, "", ""))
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
check("the bridge says which claude runs it", [(a["agent_pid"], a["agent"], a["cell"]) for a in row], [(br.p.pid, "claude", "c2")])
# A hook of before #167 says `claude_pid`: the same.
ask("agent_state", claude_pid=br.p.pid, session_id="s-2", state="permission", cwd=work)
rows = br.tool("kiri_agents")[0].splitlines()
check("kiri_agents: the states", (rows[0], sorted(r.split("\t")[0::3] for r in rows[1:])),
      ("2 agent(s) connected now:", [["(Claude Code c2)", "waiting for the person's next prompt"], ["b1 (you)", "waiting for the person to allow a tool"]]))
br.close()
# A fog someone brought (#123): a session that only edits in it is told on
# its first edit, and the fog is not cleared while another is at work.
lead, other = Client("--socket", "h.sock", "--name", "lead"), Client("--socket", "h.sock", "--name", "other")
for x in (lead, other):
    x.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
lead.tool("kiri_fog", action="enter")
first = other.tool("kiri_replace", path="h.py", old_text="x = 1", new_text="x = 2")[0]
again = other.tool("kiri_insert", path="h.py", line=2, text="y = 1")[0]
check("an edit in someone's fog is told once", ("(A deep fog is on in this editor" in first, "Do not commit them or open a pull request" in first, "deep fog" in again), (True, True, False))
check("and that the fog has no pull request yet", ("This fog has no draft pull request yet" in first, "kiri_fog_pr.py start`" in first), (True, True))
ask("agent_state", agent_pid=claude.pid, agent="claude", session_id="s-1", state="working", cwd=work, cell="c2")
text, err = lead.tool("kiri_fog", action="clear")
check("clear is refused while another session is at work", (err, text.startswith("Nothing was cleared: (Claude Code c2) still at work"), lead.tool("kiri_fog")[0].startswith("deep fog is on")), (True, True, True))
ask("agent_state", agent_pid=claude.pid, agent="claude", session_id="s-1", state="reply", cwd=work, cell="c2")
text, err = lead.tool("kiri_fog", action="clear")
check("cleared once it waits for the person", (err, "+x = 2" in text), (False, True))
lead.tool("kiri_fog", action="enter")
ask("agent_state", agent_pid=claude.pid, agent="claude", session_id="s-1", state="working", cwd=work, cell="c2")
check("or with force", lead.tool("kiri_fog", action="clear", force=True)[0].startswith("deep fog cleared"), True)
check("no fog: nothing said", "deep fog" in other.tool("kiri_insert", path="h.py", line=1, text="w = 0")[0], False)
check("a new fog: told again", "(A deep fog is on" in (lead.tool("kiri_fog", action="enter"), other.tool("kiri_insert", path="h.py", line=1, text="z = 0"))[1][0], True)
lead.tool("kiri_fog", action="clear", force=True)
lead.close(); other.close()
check("a compacted conversation is told again", hook("SessionStart", source="compact"), GUIDED + "\nexit 0")
check("SessionEnd: forgotten", (hook("SessionEnd", reason="exit"), mine()), ("exit 0", []))
# The conversation written into the project (#113): only with 'claudelog',
# only what is new, and an open log is read again.
REC = os.path.join(work, "rec.jsonl")
def said(*entries):
    with open(REC, "a") as f:
        for e in entries:
            f.write(json.dumps(e) + "\n")
said({"type": "user", "timestamp": "2026-11-25T05:30:00Z", "message": {"role": "user", "content": "fix the test"}},
     {"type": "assistant", "timestamp": "2026-11-25T05:30:05Z", "message": {"model": "claude-x", "content": [
         {"type": "thinking", "thinking": "hmm"}, {"type": "text", "text": "Looking."},
         {"type": "tool_use", "name": "Bash", "input": {"command": "cargo test " + "x" * 300}}]}},
     {"type": "user", "timestamp": "2026-11-25T05:30:09Z", "message": {"role": "user", "content": [{"type": "tool_result", "content": "ok"}]}},
     {"type": "assistant", "isSidechain": True, "message": {"content": [{"type": "text", "text": "a subagent"}]}})
hook("Stop", sid="s-4", transcript_path=REC)
check("'claudelog' off: nothing in the project", os.path.exists(os.path.join(work, ".kiri")), False)
ask("ex", cmd="silent! set claudelog")
hook("PermissionRequest", sid="s-4", transcript_path=REC, tool_name="Bash")
logs = glob.glob(os.path.join(work, ".kiri", "claude", "*", "*.md"))
check("one log, by session outside a grid", [os.path.basename(p) for p in logs], ["session-s-4.md"])
LOG = logs[0] if logs else os.path.join(work, "none")
first = open(LOG).read() if logs else ""
check("the log so far", first.split("\n", 1)[1:], ["\n- session: `s-4`\n- model: `claude-x`\n\n## 人 (" + clock({"timestamp": "2026-11-25T05:30:00Z"}) + ")\n\nfix the test\n\n"
      "## Claude (" + clock({"timestamp": "2026-11-25T05:30:05Z"}) + ")\n\nLooking.\n\n- `Bash` " + one_line({"command": "cargo test " + "x" * 300}) + "\n"])
check("a tool's input cut on one line", len(one_line({"command": "x" * 300})), 200)
ask("open", path=LOG)
said({"type": "assistant", "timestamp": "2026-11-25T05:30:12Z", "message": {"content": [{"type": "tool_use", "name": "Read", "input": {"file_path": "a.rs"}},
                                                                                         {"type": "text", "text": "Done."}]}})
open(REC, "a").write('{"type": "user", "message": {"content": "half')   # being written: not yet
hook("Stop", sid="s-4", transcript_path=REC)
now = open(LOG).read()
check("only what is new is added", now[len(first):], "- `Read` {\"file_path\": \"a.rs\"}\n\nDone.\n")
check("the open log read again", ask("get_text", path=LOG)["text"] + "\n", now)
open(REC, "a").write(' written"}}\n')
said({"type": "user", "isCompactSummary": True, "message": {"content": "This session is being continued"}},
     {"type": "user", "message": {"content": "<task-notification>\n<status>completed</status>\n</task-notification>\nand this"}})
hook("SessionEnd", sid="s-4", transcript_path=REC, reason="exit")
rest = open(LOG).read()[len(now):]
check("SessionEnd: the rest, without Claude Code's own words", (rest.startswith("\n## 人 ("), rest.count("## 人"), "half written" in rest, "and this" in rest, "<" in rest or "continued" in rest),
      (True, 2, True, True, False))
os.environ["KIRI_CELL"] = "2"
check("in a cell of the grid: by the grid's time and the cell",
      os.path.relpath(log_path({"session_id": "s-5"}, {"dir": "/d", "grid": 1764051000}), "/d"), time.strftime("%Y-%m-%d-%H%M", time.localtime(1764051000)) + "/cell-2.md")
grid_log = {"dir": os.path.join(work, "g"), "grid": 1764051000}
again = [write_log({"session_id": s, "transcript_path": REC}, grid_log, None)[0] for s in ("s-5", "s-6")]
check("Claude started again in the cell: the same file, a heading each", (again[0] == again[1], open(again[0]).read().count("# Claude Code ")), (True, 2))
del os.environ["KIRI_CELL"]
ask("ex", cmd="set noclaudelog")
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
check("gone with its process", [a for a in ask("agents")["agents"] if a.get("agent_pid") == claude.pid], [])
# Antigravity's hooks (#169): its own events and keys, and a JSON object out.
open("fake/agy", "w").write('while IFS= read -r line; do printf "%s\\n" "$line" | "$PY" "$HOOK" --agent agy; echo "exit $?"; done\n')
agy = subprocess.Popen(["/bin/sh", os.path.join(work, "fake", "agy")], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)
def agy_hook(name, **kw):
    agy.stdin.write(json.dumps({"conversationId": "c-1", "cwd": work, "workspacePaths": [work], "hookEventName": name, **kw}) + "\n"); agy.stdin.flush()
    said = []
    while not said or not said[-1].startswith("exit "):
        said.append(agy.stdout.readline().strip())
    return said
def agy_rows():
    return [(a["agent"], a["state"], a["session_id"]) for a in ask("agents")["agents"] if a.get("agent_pid") == agy.pid]
said = agy_hook("SessionStart")
check("agy SessionStart: the note as a step, waiting for a prompt", (json.loads(said[0])["injectSteps"][0]["systemMessage"]["systemMessage"],
      said[1], agy_rows()), (GUIDE.format(os.path.join(os.path.realpath(work), "h.sock"), *TOOLS["agy"]), "exit 0", [("agy", "reply", "c-1")]))
for name, kw, want in [
    ("PreInvocation", {"invocationNum": 0}, "working"),
    ("PostToolUse", {"toolCall": {"name": "read_file"}}, "working"),
    ("PreInvocation", {"invocationNum": 1}, "working"),
    ("Stop", {"fullyIdle": False, "terminationReason": "model_stop"}, "working"),   # it goes on
    ("PostInvocation", {}, "working"),   # not looked at
    ("Stop", {"fullyIdle": True, "terminationReason": "NO_TOOL_CALL"}, "reply"),
]:
    check(f"agy {name} {kw}", (agy_hook(name, **kw), [r[1] for r in agy_rows()]), (["{}", "exit 0"], [want]))
agy.stdin.close(); agy.wait(timeout=5)
check("agy: gone with its process", agy_rows(), [])
# Codex CLI's hooks (#168): Claude Code's keys, plain text out; its states
# as its documentation gives them (not yet seen with Codex itself).
open("fake/codex", "w").write('while IFS= read -r line; do printf "%s\\n" "$line" | "$PY" "$HOOK" --agent codex; echo "exit $?"; done\n')
codex = subprocess.Popen(["/bin/sh", os.path.join(work, "fake", "codex")], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)
def codex_hook(name, **kw):
    codex.stdin.write(json.dumps(ev(name, sid="x-1", transcript_path=None, model="gpt-x", **kw)) + "\n"); codex.stdin.flush()
    said = []
    while not said or not said[-1].startswith("exit "):
        said.append(codex.stdout.readline().strip())
    return said
def codex_rows():
    return [(a["agent"], a["state"], a["session_id"], a["cell"]) for a in ask("agents")["agents"] if a.get("agent_pid") == codex.pid]
check("codex SessionStart: the note as plain text, waiting for a prompt", (codex_hook("SessionStart", source="startup"), codex_rows()),
      ([GUIDE.format(os.path.join(os.path.realpath(work), "h.sock"), *TOOLS["codex"]), "exit 0"], [("codex", "reply", "x-1", "c2")]))
for name, kw, want in [
    ("UserPromptSubmit", {"turn_id": "t1", "prompt": "fix a.txt"}, "working"),
    ("PreToolUse", {"turn_id": "t1", "tool_name": "Bash", "tool_input": {"command": "ls"}}, "working"),   # not looked at
    ("PermissionRequest", {"turn_id": "t1", "tool_name": "Bash", "tool_input": {"command": "rm x"}}, "permission"),
    ("PostToolUse", {"turn_id": "t1", "tool_name": "Bash", "tool_response": "ok"}, "working"),
    ("SubagentStart", {"turn_id": "t1", "agent_id": "a1", "agent_type": "worker"}, "working"),   # not looked at
    ("PermissionRequest", {"turn_id": "t1", "agent_id": "a1", "tool_name": "Bash"}, "working"),   # a subagent's
    ("Stop", {"turn_id": "t1", "stop_hook_active": False, "last_assistant_message": "done"}, "reply"),
]:
    check(f"codex {name} {kw}", (codex_hook(name, **kw), [r[1] for r in codex_rows()]), (["exit 0"], [want]))
check("codex SessionEnd: forgotten", (codex_hook("SessionEnd", reason="other"), codex_rows()), (["exit 0"], []))
codex.stdin.close(); codex.wait(timeout=5)
# Antigravity's record of steps (#170), written the same way at its Stop.
AREC = os.path.join(work, "agy.jsonl")
def stepped(*steps):
    with open(AREC, "a") as f:
        for s in steps:
            f.write(json.dumps(s) + "\n")
stepped({"type": "USER_INPUT", "created_at": "2026-11-27T01:32:30Z", "content": "<USER_REQUEST>\nfix a.txt\n</USER_REQUEST>\n<USER_SETTINGS_CHANGE>x</USER_SETTINGS_CHANGE>"},
        {"type": "SYSTEM_MESSAGE", "created_at": "2026-11-27T01:32:30Z", "content": "<SYSTEM_MESSAGE>\nnot the person\n</SYSTEM_MESSAGE>"},
        {"type": "PLANNER_RESPONSE", "created_at": "2026-11-27T01:32:35Z", "model": "gemini-x", "tool_calls": [
            {"name": "call_mcp_tool", "args": {"Arguments": "{\"path\":\"a.txt\"}", "ServerName": "\"kiri_kiri\"", "ToolName": "\"kiri_read\""}},
            {"name": "read_file", "args": {"Path": "\"/w/b.txt\""}}]},
        {"type": "GENERIC", "created_at": "2026-11-27T01:32:37Z", "content": "1\thello"},
        {"type": "PLANNER_RESPONSE", "created_at": "2026-11-27T01:32:43Z", "model": "gemini-x", "thinking": "hmm", "content": "Done."})
ask("ex", cmd="silent! set claudelog")
agy = subprocess.Popen(["/bin/sh", os.path.join(work, "fake", "agy")], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env)
agy_hook("Stop", conversationId="a-1", fullyIdle=True, transcriptPath=AREC)
ALOG = os.path.join(work, ".kiri", "claude", time.strftime("%Y-%m-%d"), "session-a-1.md")
alog = open(ALOG).read() if os.path.exists(ALOG) else ""
check("agy: its conversation in the project", alog.split("\n", 1)[1:], ["\n- session: `a-1`\n- model: `gemini-x`\n\n## 人 (" + clock({"created_at": "2026-11-27T01:32:30Z"}) + ")\n\nfix a.txt\n\n"
      "## Antigravity (" + clock({"created_at": "2026-11-27T01:32:35Z"}) + ")\n\n- `kiri_read` {\"path\": \"a.txt\"}\n- `read_file` {\"Path\": \"/w/b.txt\"}\n\nDone.\n"])
stepped({"type": "USER_INPUT", "created_at": "2026-11-27T01:33:00Z", "content": "<USER_REQUEST>and save</USER_REQUEST>"},
        {"type": "PLANNER_RESPONSE", "created_at": "2026-11-27T01:33:05Z", "content": "Saved."})
agy_hook("PreInvocation", conversationId="a-1")
agy_hook("Stop", conversationId="a-1", fullyIdle=True, transcriptPath=AREC)
check("agy: only what is new is added", open(ALOG).read()[len(alog):] if alog else "",
      "\n## 人 (" + clock({"created_at": "2026-11-27T01:33:00Z"}) + ")\n\nand save\n\n## Antigravity (" + clock({"created_at": "2026-11-27T01:33:05Z"}) + ")\n\nSaved.\n")
agy.stdin.close(); agy.wait(timeout=5)
ask("ex", cmd="set noclaudelog")
os.write(fd, b":qa!\r")
for _ in range(50):
    if os.waitpid(pid, os.WNOHANG)[0]: break
    time.sleep(0.05)
else:
    os.kill(pid, 9); failures.append("kiri did not quit (hooks)")

os.chdir("/"); shutil.rmtree(work, ignore_errors=True)
print(f"{'FAILED: ' + ', '.join(failures) if failures else 'ok: all MCP checks passed'}")
sys.exit(1 if failures else 0)

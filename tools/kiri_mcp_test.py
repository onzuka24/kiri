"""Tests for tools/kiri_mcp.py: MCP round trips against a real kiri.

usage: python3 tools/kiri_mcp_test.py target/release/kiri
Part 1 runs the bridge with a private `kiri --embed`. Part 2 starts kiri with
a screen (a PTY) and `--listen`, and joins it with two bridges, as two agents
would. Exits 1 if a check fails.
"""
import json, os, pty, select, shutil, subprocess, sys, tempfile, threading, time

KIRI = os.path.abspath(shutil.which(sys.argv[1]) or sys.argv[1])
BRIDGE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "kiri_mcp.py")
failures = []

def check(what, got, want):
    if got != want:
        failures.append(what)
        print(f"FAIL {what}\n   got:  {got!r}\n   want: {want!r}")

class Client:
    """An MCP client over the stdio of one bridge process."""
    def __init__(self, *args):
        self.p = subprocess.Popen([sys.executable, BRIDGE, *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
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

# ---- 1. the protocol, and every tool, with a private editor -------------
c = Client("--embed", KIRI)
r = c.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
check("initialize", (r["result"]["protocolVersion"], r["result"]["serverInfo"]["name"], "tools" in r["result"]["capabilities"]), ("2025-06-18", "kiri", True))
check("initialized is a notification", c.send("notifications/initialized", notify=True), None)
check("ping", c.send("ping")["result"], {})
tools = c.send("tools/list")["result"]["tools"]
check("tools/list", [t["name"] for t in tools], ["kiri_list_buffers", "kiri_read", "kiri_replace", "kiri_edit", "kiri_insert", "kiri_search", "kiri_save", "kiri_wait_changes"])
check("every tool has a schema", all(t["inputSchema"]["type"] == "object" and t["description"] for t in tools), True)
check("unknown method", c.send("nope")["error"]["code"], -32601)
check("unknown tool", c.send("tools/call", {"name": "rm", "arguments": {}})["error"]["code"], -32602)

open("a.py", "w").write("def add(a, b):\n    return a + b\n\nprint(add(1, 2))\n")
text, err = c.tool("kiri_read", path="a.py")
check("read", (text.splitlines()[:2], err), (["     1\tdef add(a, b):", "     2\t    return a + b"], False))
check("read a range", c.tool("kiri_read", path="a.py", start_line=4, end_line=4)[0].splitlines()[0], "     4\tprint(add(1, 2))")
check("read past the end", c.tool("kiri_read", path="a.py", start_line=9)[0].startswith(os.path.realpath("a.py") + ": no lines"), True)

text, err = c.tool("kiri_replace", path="a.py", old_text="return a + b", new_text="return a + b  # sum")
check("replace", (text.startswith("replaced at line 2"), err), (True, False))
check("replace: gone", c.tool("kiri_replace", path="a.py", old_text="return a - b", new_text="x")[1], True)
text, err = c.tool("kiri_replace", path="a.py", old_text="add", new_text="x")
check("replace: not unique", ("occurs 2 times (at lines 1, 4)" in text, err), (True, True))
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
listing = c.tool("kiri_list_buffers")[0]
check("list buffers", (os.path.realpath("a.py") in listing, "b.txt\tversion" in listing and "(unsaved changes)" in listing), (True, True))
check("wait needs a shared session", c.tool("kiri_wait_changes", timeout_seconds=0.1)[1], True)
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
a, b = Client("--socket", "k.sock"), Client("--socket", "k.sock")
for x in (a, b):
    x.send("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}})
check("A reads", a.tool("kiri_read", path="s.py")[0].splitlines()[0], "     1\talpha = 1")
# B waits for a change while A edits; then both change different lines.
got = {}
t = threading.Thread(target=lambda: got.update(wait=b.tool("kiri_wait_changes", timeout_seconds=5)))
t.start(); time.sleep(0.3)
check("A replaces", a.tool("kiri_replace", path="s.py", old_text="alpha = 1", new_text="alpha = 10")[1], False)
t.join(timeout=6)
check("B is told", got.get("wait"), (f"changed: {os.path.realpath('s.py')}", False))
check("B replaces another line", b.tool("kiri_replace", path="s.py", old_text="gamma = 3", new_text="gamma = 30")[1], False)
# The same line: the second one learns what it holds now, and goes on.
check("A edits line 2", a.tool("kiri_edit", path="s.py", start_line=2, end_line=2, new_text="beta = 20", expect="beta = 2")[1], False)
text, err = b.tool("kiri_edit", path="s.py", start_line=2, end_line=2, new_text="beta = 200", expect="beta = 2")
check("B's edit of line 2 is refused", ("     2\tbeta = 20" in text, err), (True, True))
check("B retries on what is there", b.tool("kiri_edit", path="s.py", start_line=2, end_line=2, new_text="beta = 200", expect="beta = 20")[1], False)
# A file that is not on screen; the screen stays where it was.
check("A makes another file", a.tool("kiri_insert", path="other.txt", line=1, text="hello")[1], False)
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

os.chdir("/"); shutil.rmtree(work, ignore_errors=True)
print(f"{'FAILED: ' + ', '.join(failures) if failures else 'ok: all MCP checks passed'}")
sys.exit(1 if failures else 0)

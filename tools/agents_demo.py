"""Demo: two 'agents' and a human share one kiri session.

usage: python3 tools/agents_demo.py target/release/kiri <work dir>
Part 1 drives `kiri --embed` over stdio. Part 2 starts the TUI in a PTY with
`--listen`, connects two socket clients, shows optimistic concurrency
(`if_version` -> 409), change notifications, and a human typing meanwhile.
Then the two things that let several agents work at once: `path` (edit a
file that is not on screen) and `expect` (a conflict only when the lines
being replaced have changed, with what they hold now in the answer).
<work dir> must be short: macOS limits Unix socket paths to 104 bytes.
"""
import json, os, pty, select, shutil, socket, struct, fcntl, termios, time, subprocess, sys
# Resolve before chdir: accepts a relative path or a name on PATH.
kiri, d = os.path.abspath(shutil.which(sys.argv[1]) or sys.argv[1]), sys.argv[2]
os.chdir(d); path, sock = "shared.py", "kiri.sock"
open(path, "w").write("def add(a, b):\n    return a + b\n")

# 1) --embed: stdio JSON lines
p = subprocess.Popen([kiri, "--embed", path], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
def call(m, params=None, i=[0]):
    i[0] += 1
    p.stdin.write(json.dumps({"id": i[0], "method": m, "params": params or {}}) + "\n"); p.stdin.flush()
    return json.loads(p.stdout.readline())
st = call("state")["result"]
print("embed state:", st["mode"], st["line_count"], "lines, version", st["version"])
print("embed get_lines:", call("get_lines")["result"]["lines"])
print("embed keys ggA  # sum<Esc>:", call("keys", {"keys": "ggA  # sum<Esc>"})["result"]["modified"])
print("embed search:", call("search", {"pattern": "\\<a\\>"})["result"]["matches"])
print("embed bad method:", call("nope")["error"]["code"])
call("quit", {"force": True}); p.wait()

# 2) --listen: interactive UI in a PTY + two socket clients
pid, fd = pty.fork()
if pid == 0:
    os.environ["TERM"] = "xterm"; os.execv(kiri, [kiri, "--clean", "--listen", sock, path])
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
def drain(t=0.3):
    end = time.time() + t
    while time.time() < end:
        if select.select([fd], [], [], 0.03)[0]:
            try: os.read(fd, 65536)
            except OSError: return
drain(0.6)
class Agent:
    def __init__(self, name):
        self.name, self.s = name, socket.socket(socket.AF_UNIX); self.s.connect(sock); self.f = self.s.makefile("rw"); self.n = 0
    def call(self, m, params=None):
        self.n += 1
        self.f.write(json.dumps({"id": self.n, "method": m, "params": params or {}}) + "\n"); self.f.flush()
        while True:
            # Keep reading the screen while waiting: a terminal always does,
            # and kiri stops if nobody takes what it draws.
            while not select.select([self.s], [], [], 0.02)[0]:
                drain(0.02)
            msg = json.loads(self.f.readline())
            if msg.get("id") == self.n: return msg
            if msg.get("method") == "agents_changed":
                print(f"  [{self.name}] notification: agents_changed -> {len(msg['params']['agents'])} connected")
            else:
                print(f"  [{self.name}] notification: changed -> version {msg['params']['version']}")
A, B = Agent("A"), Agent("B")
B.call("subscribe")
v = A.call("state")["result"]["version"]
ra = A.call("set_lines", {"start": 0, "end": 0, "lines": ['"""math helpers"""'], "if_version": v})
print("A inserts docstring with if_version:", "ok" if "result" in ra else ra["error"])
rb = B.call("insert", {"at": {"line": 2, "col": 0}, "text": "# B was here\n", "if_version": v})
print("B uses the stale version:", rb.get("error", {}).get("code"), rb.get("error", {}).get("message"))
v2 = B.call("state")["result"]["version"]
rb = B.call("insert", {"at": {"line": 3, "col": 0}, "text": "x", "if_version": v2})
print("B inserts past the end:", rb.get("error", {}).get("code"), rb.get("error", {}).get("message"))
rb = B.call("set_lines", {"start": 3, "lines": ["", "def mul(a, b):", "    return a * b"], "if_version": v2})
print("B retries with fresh version:", "ok" if "result" in rb else rb["error"])
# `path`: an agent works on another file; the screen stays on shared.py.
other = os.path.abspath("other.py"); open(other, "w").write("x = 1\n")
ra = A.call("set_lines", {"path": other, "start": 1, "lines": ["y = 2"]})
print("A edits other.py off screen:", ra["result"]["line_count"], "lines; the screen shows", os.path.basename(A.call("state")["result"]["path"]))
# `expect`: both read the file, then change different lines: no conflict.
lines = A.call("get_lines")["result"]["lines"]
ra = A.call("set_lines", {"start": 1, "end": 2, "lines": ["def add(a: int, b: int) -> int:"], "expect": [lines[1]]})
rb = B.call("set_lines", {"start": 5, "end": 6, "lines": ["    return a * b  # product"], "expect": [lines[5]]})
print("A and B change different lines with expect:", "ok" if "result" in ra and "result" in rb else (ra, rb))
# The same line: B is told what it holds now, and goes on from that.
rb = B.call("set_lines", {"start": 1, "end": 2, "lines": ["def add(a, b):  # B"], "expect": [lines[1]]})
now = rb["error"]["data"]["lines"]
print("B wants the line A changed:", rb["error"]["code"], "-> it holds", now)
rb = B.call("set_lines", {"start": 1, "end": 2, "lines": [now[0] + "  # checked by B"], "expect": now})
print("B retries on what is there:", "ok" if "result" in rb else rb["error"])
print("A saves other.py by path:", "ok" if "result" in A.call("save", {"path": other}) else "failed")
os.write(fd, b"Go\x15print(add(2, 3))\x1b"); drain(0.4)   # the human types in the TUI meanwhile
print("final lines:", json.dumps(A.call("get_lines")["result"]["lines"], ensure_ascii=False))
os.write(fd, b":wq\r"); drain(0.5); os.waitpid(pid, 0)
print("--- saved file ---"); print(open(path).read(), end="")
print("--- other.py ---"); print(open(other).read(), end="")
print("socket removed on exit:", not os.path.exists(sock))

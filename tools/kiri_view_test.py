"""Tests for tools/kiri_view.py, the window in the browser (#71).

usage: python3 tools/kiri_view_test.py target/release/kiri [--bench]
Starts kiri with a screen (a PTY) and `--listen`, and the view on it (found
from the session file, as the MCP bridge finds it). Checks that only the
token and the Host 127.0.0.1 / localhost get an answer, the page, and over
SSE that an agent's edit through RPC arrives in the fog map and the diff,
as do the agents, a ghost's report, the deep fog, a save and the end of
the session.
`--bench` also measures an agent's RPC round trip with and without the
view (#52). Exits 1 if a check fails.
"""
import http.client, json, os, pty, queue, re, select, shutil, socket, statistics, subprocess, sys, tempfile, threading, time

KIRI = os.path.abspath(shutil.which(sys.argv[1]) or sys.argv[1])
VIEW = os.path.join(os.path.dirname(os.path.abspath(__file__)), "kiri_view.py")
BENCH = "--bench" in sys.argv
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


class Events:
    """The SSE stream of a view, read on a thread."""
    def __init__(self, port, token):
        self.q = queue.Queue()
        self.c = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
        self.c.request("GET", f"/events?t={token}")
        self.r = self.c.getresponse()
        self.type = self.r.getheader("Content-Type")
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        event = None
        try:
            for line in self.r:
                line = line.decode().rstrip("\n")
                if line.startswith("event: "):
                    event = line[7:]
                elif line.startswith("data: "):
                    self.q.put((event, json.loads(line[6:])))
        except (OSError, ValueError):
            pass
        self.q.put(("closed", None))

    def wait(self, what, pred=lambda d: True, timeout=6):
        """The data of the first `what` event for which `pred` holds."""
        end = time.time() + timeout
        while time.time() < end:
            try:
                event, data = self.q.get(timeout=max(end - time.time(), 0.01))
            except queue.Empty:
                break
            if event == what and pred(data):
                return data
        return None


def get(port, path, host=None):
    c = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    c.putrequest("GET", path, skip_host=True)
    c.putheader("Host", host or f"127.0.0.1:{port}")
    c.endheaders()
    r = c.getresponse()
    body = r.read().decode()
    c.close()
    return r.status, r, body


def start_view(*args):
    p = subprocess.Popen([sys.executable, VIEW, *args], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    url = p.stdout.readline().strip()
    m = re.fullmatch(r"http://127\.0\.0\.1:(\d+)/\?t=([A-Za-z0-9_-]+)", url)
    if not m:
        print(f"FAIL the view printed {url!r}: {p.stderr.read() if p.poll() is not None else ''}")
        sys.exit(1)
    return p, int(m[1]), m[2]


def changes(diff):
    return [line for line in diff.splitlines() if line[:1] in "+-" and line[:3] not in ("+++", "---")]


def rpc_times(agent, n):
    """Round trips (µs) of `n` small edits to b.txt."""
    out = []
    for i in range(n):
        t = time.perf_counter()
        agent.call("edit", path="b.txt", start={"line": i % 1000, "col": 0}, end={"line": i % 1000, "col": 0}, text="x")
        out.append((time.perf_counter() - t) * 1e6)
    return out


work = tempfile.mkdtemp(prefix="kview-")   # the socket is named relative to it: socket paths are limited
os.chdir(work)
os.environ["XDG_STATE_HOME"] = os.path.join(work, "state")
os.environ.pop("KIRI_SOCKET", None)   # given by a kiri this runs under (#108): not ours
open("a.py", "w").write("alpha = 1\nbeta = 2\ngamma = 3\n")
open("d.md", "w").write("# d\n\n```mermaid\ngraph TD; A-->B\n```\n\n```sh\nls\n```\n")
open("b.txt", "w").write("".join(f"line {i} of a file to edit\n" for i in range(2000)))
open("fake.js", "w").write("/* not mermaid */\n")

pid, fd = pty.fork()
if pid == 0:
    os.environ["TERM"] = "xterm"; os.execv(KIRI, [KIRI, "--clean", "--listen", "k.sock", "a.py"])
def reader():   # a terminal always reads what is drawn
    while True:
        try:
            if select.select([fd], [], [], 0.1)[0] and not os.read(fd, 65536): return
        except OSError: return
threading.Thread(target=reader, daemon=True).start()
for _ in range(100):
    if os.path.exists("k.sock"): break
    time.sleep(0.05)
alice = Agent("alice")
alice.call("open", path="d.md", background=True)
if BENCH:
    alice.call("open", path="b.txt", background=True)
    rpc_times(alice, 200)   # warm up
    alone = rpc_times(alice, 2000)
    # A subscriber that only listens: what kiri's `changed` costs by itself.
    sub = Agent("listener", "viewer")
    sub.call("subscribe")
    threading.Thread(target=lambda: [None for _ in sub.r], daemon=True).start()
    rpc_times(alice, 200)
    listened = rpc_times(alice, 2000)
    sub.s.close()

# ---- the view finds the session; only the token and the local host -------
view, port, token = start_view()
check("no token", get(port, "/")[0], 403)
check("a wrong token", get(port, "/?t=" + "x" * len(token))[0], 403)
check("another host (DNS rebinding)", get(port, f"/?t={token}", host=f"evil.example:{port}")[0], 403)
check("events need the token too", get(port, "/events?t=nope")[0], 403)
status, r, page = get(port, f"/?t={token}", host=f"localhost:{port}")
check("the page", (status, r.getheader("Content-Type"), "EventSource" in page), (200, "text/html; charset=utf-8", True))
check("the token is not sent on to other sites", r.getheader("Referrer-Policy"), "no-referrer")
check("mermaid.js only when there is a diagram", ("<script src" in page, "mermaid@11" in page), (False, True))
check("no local mermaid.js without --mermaid", get(port, f"/mermaid.js?t={token}")[0], 404)

# ---- what is there when a page comes -------------------------------------
ev = Events(port, token)
check("SSE", ev.type, "text/event-stream; charset=utf-8")
hello = ev.wait("hello")
files = {f["path"]: f for f in hello["files"]}
check("hello: the session's files", {"a.py", "d.md"} <= set(files), True)
check("hello: a column of lines", (files["a.py"]["lines"], files["a.py"]["shape"]), (3, [[0, 9], [0, 8], [0, 9]]))
check("hello: nothing changed yet", (files["a.py"]["heat"], files["a.py"]["diff"]), ([], ""))
check("hello: the diagram, not the sh block", files["d.md"]["mermaid"], ["graph TD; A-->B"])
roles = {a["name"]: a["role"] for a in hello["agents"]}
check("hello: the view is a viewer, alice an agent", (roles.get("kiri view"), roles.get("alice")), ("viewer", "agent"))
check("hello: no fog", hello["fog"], {"deepfog": False, "files": []})
check("the view is not counted as an agent", sum(a["role"] == "agent" for a in alice.call("agents")["agents"]), 1)

# ---- an agent's edit arrives: the fog map and the diff --------------------
t0 = time.time()
alice.call("set_lines", path="a.py", start=1, end=2, lines=["beta = 20", "delta = 4"])
got = ev.wait("files", lambda d: any(f["path"] == "a.py" for f in d["files"]))
a = got and next(f for f in got["files"] if f["path"] == "a.py")
check("edit: arrives", bool(a), True)
if a:
    check("edit: the changed lines are in the fog", [i for i, t in a["heat"]], [1, 2])
    check("edit: just now", all(t0 - 1 <= t <= time.time() + 1 for i, t in a["heat"]), True)
    check("edit: the diff since saved", changes(a["diff"]), ["-beta = 2", "+beta = 20", "+delta = 4"])
    check("edit: the hunk", a["diff"].splitlines()[2], "@@ -1,3 +1,4 @@")
    check("edit: unsaved", a["modified"], True)
check("agents: alice is at a.py", bool(ev.wait("agents", lambda d: any(x["name"] == "alice" and x["file"] == "a.py" for x in d["agents"]))), True)
alice.call("set_lines", path="d.md", start=3, end=4, lines=["graph LR; B-->C"])
got = ev.wait("files", lambda d: any(f["path"] == "d.md" for f in d["files"]))
check("a diagram changes", got and next(f for f in got["files"] if f["path"] == "d.md")["mermaid"], ["graph LR; B-->C"])

# ---- a ghost's report (#102) arrives with the agents ---------------------
ghost = Agent("check", "ghost")
item = {"path": "a.py", "line": 2, "col": 1, "severity": "error", "text": "broken"}
ghost.call("report", items=[item])
got = ev.wait("agents", lambda d: any(x["role"] == "ghost" and x.get("report") for x in d["agents"]))
check("ghost: its report reaches the page", got and [x["report"] for x in got["agents"] if x["role"] == "ghost"], [[item]])
check("ghost: the page has a place for it", 'id="ghosts"' in page and "showGhosts" in page, True)
ghost.s.shutdown(socket.SHUT_RDWR)   # close() alone leaves the files of makefile open
check("ghost: gone, its report with it", bool(ev.wait("agents", lambda d: all(x["role"] != "ghost" for x in d["agents"]))), True)

# ---- the deep fog --------------------------------------------------------
alice.call("fog", enter=True)
check("fog: comes", ev.wait("fog", lambda d: d["deepfog"]), {"deepfog": True, "files": []})
alice.call("set_lines", path="a.py", start=0, end=1, lines=["alpha = 10"])
got = ev.wait("fog", lambda d: d["files"])
check("fog: the file changed in it", got and [(f["path"], f["added"], f["removed"]) for f in got["files"]], [("a.py", 1, 1)])
alice.call("fog", clear=True)
check("fog: clears", ev.wait("fog", lambda d: not d["deepfog"]), {"deepfog": False, "files": []})
st = alice.call("state")
got = ev.wait("files", lambda d: True, timeout=1)
check("the [deep fog] tab (no file) is not a column", got is None or all(p in ("a.py", "d.md", "b.txt") for p in got["order"]), True)
check("the [deep fog] tab opened", st["tabs"], 2)

# ---- a save: no changes since saved, the fog map stays --------------------
alice.call("save", path="a.py")
got = ev.wait("files", lambda d: any(f["path"] == "a.py" and not f["modified"] for f in d["files"]))
a = got and next(f for f in got["files"] if f["path"] == "a.py")
check("save: nothing since saved", a and (a["diff"], [i for i, t in a["heat"]]), ("", [0, 1, 2]))

# ---- a second view, with a local mermaid.js ------------------------------
view2, port2, token2 = start_view("--socket", "k.sock", "--mermaid", "fake.js")
status, r, page = get(port2, f"/?t={token2}")
check("--mermaid: the page loads it from here", ("mermaid.js?t=" in page, "cdn.jsdelivr" in page, "'self'" in r.getheader("Content-Security-Policy")), (True, False, True))
check("--mermaid: served", get(port2, f"/mermaid.js?t={token2}")[2], "/* not mermaid */\n")
check("the other view's token does not open this one", get(port2, f"/?t={token}")[0], 403)
view2.terminate(); view2.wait(timeout=5)

if BENCH:
    rpc_times(alice, 200)
    viewed = rpc_times(alice, 2000)
    for name, xs in (("alone           ", alone), ("a bare listener ", listened), ("with the view   ", viewed)):
        xs = sorted(xs)
        print(f"edit round trip {name}: median {statistics.median(xs):.0f} µs, p90 {xs[len(xs) * 9 // 10]:.0f} µs")

# ---- the session ends ----------------------------------------------------
try:
    alice.call("quit", force=True)
except ValueError:
    pass   # gone before it answered
check("gone: the page hears it", ev.wait("gone") is not None, True)
try:
    view.wait(timeout=5)
    check("gone: the view ends", (view.returncode, view.stderr.read().strip()), (0, "kiri closed the session"))
except subprocess.TimeoutExpired:
    check("gone: the view ends", "still running", "ended")
    view.kill()
try:
    os.waitpid(pid, 0)
except ChildProcessError:
    pass
os.chdir("/")
shutil.rmtree(work, ignore_errors=True)
if failures:
    print(f"{len(failures)} failed")
    sys.exit(1)
print("ok")

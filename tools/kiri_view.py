#!/usr/bin/env python3
"""A window in the browser that shows the fog of a kiri session (#71).

    python3 tools/kiri_view.py [--socket SOCK] [--port N] [--open] [--mermaid PATH]

It joins a `kiri --listen` session (the one of `--socket`, else the one
working in this directory, found as plugin/kiri_mcp.py finds it) as a
`viewer`, which is not counted as an agent, and serves one page on
127.0.0.1. The page shows:

- the fog map: every file of the session as a column of its lines; a line
  that changed is covered by dense fog, which thins out over 30 seconds.
  Who changed it is not shown (#49).
- the live diff of every file since it was last saved (the file on disk
  when the view first saw the buffer modified, the buffer itself once it is
  saved), as `:Gaslight` shows it.
- the deep fog and the agents connected now, at the top, and under them
  what each ghost (tools/kiri_ghost.py, #102) reports now.
- the diagrams of ```mermaid blocks in Markdown files and of `.mmd` files,
  drawn by mermaid.js, which is loaded (from a CDN, a pinned version, or
  `--mermaid PATH`) only when there is a diagram to draw.

The page streams file contents, so each start makes a token that must be
in the URL, and only the Host 127.0.0.1 / localhost is answered (a page
of another site cannot reach the view through DNS rebinding). Only the
standard library is used; nothing is added to kiri.

kiri says `changed` when buffers change; the view reads again (`get_text`)
only the buffers whose version moved, at most ten times a second, and diffs
in Python. The deep fog's own file list costs the editor a diff of every
file, so it is asked for at most every two seconds.
"""
import argparse, collections, difflib, hmac, http.server, json, os, queue, re, secrets, sys, threading, time, webbrowser

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "plugin"))
from kiri_mcp import connect_unix, find_session  # noqa: E402

MERMAID_CDN = "https://cdn.jsdelivr.net/npm/mermaid@11.4.1/dist/mermaid.min.js"
FADE = 30.0             # seconds a changed line stays in the fog map
BATCH = 0.1             # `changed` notifications within this are read together
FOG_EVERY = 2.0         # the least time between two `fog` reports
DIFF_MAX = 200_000      # characters of diff sent for one file
SHAPE_MAX = 120         # columns of a line drawn in the map


class Gone(Exception):
    """kiri closed the session."""


class Session:
    """One connection to kiri's socket. A thread reads every line; answers
    go to `call`, notifications wait for `next`."""

    def __init__(self, path):
        self.sock = connect_unix(path)
        self.w = self.sock.makefile("w", encoding="utf-8")
        self.q = queue.Queue()
        self.held = collections.deque()
        self.n = 0
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        try:
            for line in self.sock.makefile("r", encoding="utf-8"):
                if line.strip():
                    self.q.put(json.loads(line))
        except (OSError, ValueError):
            pass
        self.q.put(None)

    def call(self, method, **params):
        self.n += 1
        try:
            self.w.write(json.dumps({"id": self.n, "method": method, "params": params}, ensure_ascii=False) + "\n")
            self.w.flush()
        except OSError:
            raise Gone()
        while True:
            try:
                msg = self.q.get(timeout=30)
            except queue.Empty:
                raise Gone()
            if msg is None:
                raise Gone()
            if msg.get("id") == self.n:
                if "error" in msg:
                    raise RuntimeError(msg["error"].get("message", "error"))
                return msg["result"]
            self.held.append(msg)

    def next(self, timeout):
        """The next notification; None if none came within `timeout`."""
        if self.held:
            return self.held.popleft()
        try:
            msg = self.q.get(timeout=max(timeout, 0))
        except queue.Empty:
            return None
        if msg is None:
            raise Gone()
        return msg


def split(text):
    return text.split("\n") if text else []


def trim(a, b):
    """The lengths of the common head and tail of two lists of lines."""
    n = min(len(a), len(b))
    p = 0
    while p < n and a[p] == b[p]:
        p += 1
    s = 0
    while s < n - p and a[-1 - s] == b[-1 - s]:
        s += 1
    return p, s


def unified(name, a, b):
    """The unified diff of `a` to `b` (lists of lines), diffing only what
    lies between their common head and tail."""
    p, s = trim(a, b)
    if p == len(a) == len(b):
        return ""
    lo = max(p - 3, 0)
    ea, eb = len(a) - max(s - 3, 0), len(b) - max(s - 3, 0)
    out = [f"--- a/{name}", f"+++ b/{name}"]

    def shift(m):
        def one(start, count):
            start = int(start) + lo
            return f"{start},{count}" if count is not None else str(start)
        return f"@@ -{one(m[1], m[2])} +{one(m[3], m[4])} @@"

    for line in list(difflib.unified_diff(a[lo:ea], b[lo:eb], n=3, lineterm=""))[2:]:
        out.append(re.sub(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", shift, line) if line.startswith("@@") else line)
    text = "\n".join(out)
    if len(text) > DIFF_MAX:
        text = text[:DIFF_MAX] + f"\n… ({len(text) - DIFF_MAX} more characters)"
    return text


FENCE = re.compile(r"^ {0,3}(`{3,}|~{3,})\s*(\S*)")


def diagrams(path, lines):
    """The mermaid sources of a file: its ```mermaid blocks, or the whole
    of a `.mmd` file."""
    ext = os.path.splitext(path)[1].lower()
    if ext in (".mmd", ".mermaid"):
        text = "\n".join(lines).strip()
        return [text] if text else []
    if ext not in (".md", ".markdown"):
        return []
    out, body, fence = [], None, None
    for line in lines:
        m = FENCE.match(line)
        if fence is None:
            if m:
                fence = m[1]
                body = [] if m[2].lower() == "mermaid" else None
        elif m and m[1][0] == fence[0] and len(m[1]) >= len(fence) and not m[2]:
            if body is not None and "\n".join(body).strip():
                out.append("\n".join(body))
            fence, body = None, None
        elif body is not None:
            body.append(line)
    return out


class File:
    def __init__(self, path, shown):
        self.path, self.shown = path, shown
        self.version = None
        self.modified = False
        self.lines = []
        self.heat = []          # per line: when it last changed (0: not seen to)
        self.base = None        # the lines as last saved

    def take(self, lines, now):
        """The buffer now holds `lines`: carry each unchanged line's time
        over, and stamp the changed ones (and where lines went) with `now`."""
        old, heat = self.lines, self.heat
        p, s = trim(old, lines)
        a, b = old[p:len(old) - s], lines[p:len(lines) - s]
        mid, marks = [], []
        if not a or not b or len(a) * len(b) > 1_000_000:
            mid = [now] * len(b)
            if a and not b:
                marks.append(p)
        else:
            for tag, i1, i2, j1, j2 in difflib.SequenceMatcher(None, a, b, autojunk=False).get_opcodes():
                if tag == "equal":
                    mid += heat[p + i1:p + i2]
                else:
                    mid += [now] * (j2 - j1)
                    if tag == "delete":
                        marks.append(p + j1)
        self.heat = heat[:p] + mid + heat[len(old) - s:]
        self.lines = lines
        for m in marks:
            if lines:
                self.heat[min(m, len(lines) - 1)] = now

    def record(self, now):
        shape = []
        for line in self.lines:
            line = line.replace("\t", "    ")
            ind = len(line) - len(line.lstrip(" "))
            shape.append([min(ind, SHAPE_MAX), min(len(line), SHAPE_MAX)])
        return {
            "path": self.shown,
            "lines": len(self.lines),
            "modified": self.modified,
            "shape": shape,
            "heat": [[i, t] for i, t in enumerate(self.heat) if t > now - FADE],
            "diff": unified(self.shown, self.base or [], self.lines) if self.base is not None else "",
            "mermaid": diagrams(self.path, self.lines),
        }


class View:
    """What the page shows, kept from kiri's notifications, and the pages
    that are listening."""

    def __init__(self, sess, cwd):
        self.sess, self.cwd = sess, cwd
        self.lock = threading.Lock()
        self.files = {}         # the buffer's path as kiri gives it -> File
        self.order = []
        self.agents = []
        self.fog = {"deepfog": False, "files": []}
        self.clients = set()

    # ---- the pages -----------------------------------------------------

    def snapshot(self, now):
        return {"now": now, "cwd": self.cwd, "order": [self.files[p].shown for p in self.order],
                "files": [self.files[p].record(now) for p in self.order], "agents": self.agents, "fog": self.fog}

    def listen(self):
        """A new page: its queue, which starts with everything there is."""
        q = queue.Queue(maxsize=1000)
        with self.lock:
            q.put(("hello", self.snapshot(time.time())))
            self.clients.add(q)
        return q

    def leave(self, q):
        with self.lock:
            self.clients.discard(q)

    def send(self, event, data):
        """To every page (call with the lock). A page that does not keep up
        is dropped; its EventSource comes back and starts over."""
        for q in list(self.clients):
            try:
                q.put_nowait((event, data))
            except queue.Full:
                self.clients.discard(q)

    # ---- kiri ----------------------------------------------------------

    def shown(self, path):
        full = os.path.join(self.cwd, path)
        rel = os.path.relpath(full, self.cwd)
        return path if rel.startswith("..") else rel

    def disk(self, path):
        try:
            with open(os.path.join(self.cwd, path), encoding="utf-8", errors="replace", newline="") as f:
                text = f.read().replace("\r\n", "\n")
        except OSError:
            return []
        return split(text[:-1] if text.endswith("\n") else text)

    def refresh(self, st):
        """`st` is kiri's state: read again the buffers whose version moved."""
        now = time.time()
        bufs = [b for b in st.get("buffers", []) if b.get("path")]
        changed = []
        for b in bufs:
            path = b["path"]
            f = self.files.get(path)
            if f is None:
                f = File(path, self.shown(path))
            moved = f.version != b["version"]
            if moved:
                try:
                    got = self.sess.call("get_text", path=path)
                except RuntimeError:
                    continue
                lines = split(got["text"])
                if f.version is None:
                    f.lines, f.heat = lines, [0] * len(lines)
                else:
                    f.take(lines, now)
                f.version = got["version"]
            if f.base is None:
                f.base = self.disk(path) if b["modified"] else list(f.lines)
            elif not b["modified"] and (moved or f.modified):
                f.base = list(f.lines)  # saved (or back to what was)
            if moved or f.modified != b["modified"] or path not in self.files:
                f.modified = b["modified"]
                changed.append(f)
            self.files[path] = f
        order = [b["path"] for b in bufs if b["path"] in self.files]
        with self.lock:
            for p in set(self.files) - set(order):
                del self.files[p]
            if changed or order != self.order:
                self.order = order
                self.send("files", {"now": now, "order": [self.files[p].shown for p in order],
                                    "files": [f.record(now) for f in changed]})

    def set_agents(self, agents):
        with self.lock:
            self.agents = agents
            self.send("agents", {"now": time.time(), "agents": agents})

    def set_fog(self, fog):
        fog = {"deepfog": fog.get("deepfog", False), "files": fog.get("files", [])}
        with self.lock:
            if fog != self.fog:
                self.fog = fog
                self.send("fog", fog)

    def run(self):
        """Follow kiri until it closes the session."""
        while True:
            self.step()

    def start(self):
        """What there is when the view joins (before any page can ask)."""
        self.refresh(self.sess.call("subscribe"))
        self.set_agents(self.sess.call("agents")["agents"])
        self.set_fog(self.sess.call("fog"))
        self.pending, self.first = None, 0.0
        self.fog_due, self.fog_at = False, time.time()
        self.polled = time.time()

    def due(self, now):
        """When the fog should be asked about next. Off, it costs the editor
        nothing, so at once; in a fog, at most every FOG_EVERY seconds."""
        return now if not self.fog["deepfog"] else self.fog_at + FOG_EVERY

    def step(self):
        """Wait for one notification (or a timeout) and act on it."""
        now = time.time()
        waits = [1.0]
        if self.pending:
            waits.append(self.first + BATCH - now)
        if self.fog_due:
            waits.append(self.due(now) - now)
        msg = self.sess.next(min(waits))
        if msg:
            if msg.get("method") == "changed":
                if self.pending is None:
                    self.first = time.time()
                self.pending = msg["params"]
            elif msg.get("method") == "agents_changed":
                self.set_agents(msg["params"].get("agents", []))
                # The fog coming or going changes no buffer: kiri says
                # `agents_changed` then. Whether it cleared, `state` tells
                # cheaply; what is in it waits its turn.
                if self.fog["deepfog"] and not self.sess.call("state").get("deepfog"):
                    self.fog_at = 0.0
                self.fog_due = True
        now = time.time()
        if msg is None and not self.pending and now >= self.polled + 1.0:
            # A save changes no version, so kiri says nothing of it: when
            # all is quiet, ask (`state` is cheap) whether something was saved.
            self.polled = now
            self.refresh(self.sess.call("state"))
        if self.pending and now >= self.first + BATCH:
            st, self.pending = self.pending, None
            self.refresh(st)
            if st.get("deepfog", False) != self.fog["deepfog"]:
                self.fog_at = 0.0
            self.fog_due = True
        if self.fog_due and now >= self.due(now):
            self.fog_due, self.fog_at = False, now
            self.set_fog(self.sess.call("fog"))


PAGE = r"""<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>kiri view</title>
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
body { margin: 0; font: 13px/1.4 ui-monospace, Menlo, monospace; background: #15181d; color: #c8ccd4; }
header { position: sticky; top: 0; background: #1d2128; padding: 8px 12px; border-bottom: 1px solid #2c313a; z-index: 1; }
header b { color: #e6e9ef; }
#fogbadge { padding: 1px 6px; border-radius: 3px; background: #2c313a; }
#fogbadge.on { background: #8a93a6; color: #15181d; }
#agents span { margin-right: 14px; } .idle { color: #6b7280; } .waiting { color: #15181d; background: #e5c07b; padding: 0 4px; border-radius: 3px; }
#ghosts div { margin-top: 2px; } #ghosts div div { margin: 0 0 0 2em; white-space: pre-wrap; } #ghosts .error { color: #e07b7b; } #ghosts .warning { color: #d9b45f; } #ghosts .info { color: #6cb6d9; }
h2 { font-size: 13px; color: #8a93a6; margin: 16px 12px 6px; text-transform: uppercase; letter-spacing: .08em; }
#map { display: flex; gap: 14px; padding: 0 12px; overflow-x: auto; align-items: flex-start; }
.col { flex: none; } .col div { width: 120px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: #9aa3b2; }
canvas { display: block; background: #1a1e24; }
details { margin: 0 12px 8px; } summary { cursor: pointer; color: #e6e9ef; }
pre { margin: 4px 0; padding: 6px 8px; background: #1a1e24; overflow-x: auto; }
.add { color: #7fc47f; } .del { color: #e07b7b; } .hunk { color: #6cb6d9; } .none { color: #6b7280; margin: 0 12px; }
.diagram { margin: 0 12px 12px; padding: 8px; background: #1a1e24; } .diagram .err { color: #e07b7b; white-space: pre-wrap; }
</style></head><body>
<header><b>kiri view</b> <span id="cwd"></span> · deep fog <span id="fogbadge">off</span> <span id="fogfiles"></span>
<div id="agents"></div><div id="ghosts"></div><div id="status"></div></header>
<h2>fog map</h2><div id="map"></div>
<h2>changes since saved</h2><div id="diffs"></div>
<h2 id="dgh" hidden>diagrams</h2><div id="diagrams"></div>
<script nonce="__NONCE__">
const CONF = __CONF__, T = new URLSearchParams(location.search).get("t");
const files = new Map(), cols = new Map(), diffs = new Map(), drawn = new Map();
let order = [], skew = 0, agents = [], agentsAt = 0, mermaidP = null, dn = 0;
const $ = id => document.getElementById(id);
function el(tag, cls, text) { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; }
const es = new EventSource("events?t=" + encodeURIComponent(T));
es.addEventListener("hello", e => { const d = JSON.parse(e.data); files.clear(); $("cwd").textContent = d.cwd; take(d); fog(d.fog); setAgents(d); });
es.addEventListener("files", e => take(JSON.parse(e.data)));
es.addEventListener("agents", e => setAgents(JSON.parse(e.data)));
es.addEventListener("fog", e => fog(JSON.parse(e.data)));
es.addEventListener("gone", () => { es.close(); $("status").textContent = "the kiri session has ended"; });
function take(d) {
  skew = Date.now() / 1000 - d.now;
  for (const f of d.files) files.set(f.path, f);
  order = d.order;
  for (const k of [...files.keys()]) if (!order.includes(k)) files.delete(k);
  render();
}
function fog(f) {
  $("fogbadge").textContent = f.deepfog ? "on" : "off"; $("fogbadge").className = f.deepfog ? "on" : "";
  $("fogfiles").textContent = f.deepfog ? f.files.map(x => `${x.path} +${x.added} −${x.removed}`).join("  ") : "";
}
function setAgents(d) { agents = d.agents; agentsAt = Date.now() / 1000; showAgents(); showGhosts(); }
function showGhosts() {
  const box = $("ghosts"); box.replaceChildren();
  for (const g of agents.filter(a => a.role === "ghost")) {
    const items = g.report || [], d = el("div");
    d.append(el("b", null, `ghost ${g.name || "#" + g.connection}: `), el("span", "idle", items.length ? `${items.length} found` : "nothing found"));
    for (const it of items) {
      const at = it.path ? it.path + (it.line ? `:${it.line}` + (it.col ? `:${it.col}` : "") : "") + " " : "";
      d.append(el("div", it.severity, `${at}${it.severity}: ${it.text}`));
    }
    box.append(d);
  }
}
function showAgents() {
  const box = $("agents"); box.replaceChildren();
  const list = agents.filter(a => a.role === "agent"), viewers = agents.filter(a => a.role === "viewer").length;
  box.append(el("span", null, list.length ? `${list.length} agent${list.length > 1 ? "s" : ""}:` : "no agents"));
  for (const a of list) {
    // A Claude Code session whose bridge has not connected has no connection (#104).
    const who = a.name || (a.connection == null ? `${a.agent || "claude"} ${a.cell || a.agent_pid}` : `#${a.connection}`);
    const s = el("span", null, who + (a.fog ? " [fog]" : "") + (a.file ? " " + a.file : ""));
    if (a.idle_s != null) s.append(el("span", "idle", ` ${Math.round(a.idle_s + Date.now() / 1000 - agentsAt)}s`));
    // What its hooks said: waiting for the person stands out.
    if (a.state === "working") s.append(el("span", "idle", " at work"));
    else if (a.state) s.append(document.createTextNode(" "), el("span", "waiting", a.state === "permission" ? "allow?" : "your turn"));
    box.append(s);
  }
  if (viewers) box.append(el("span", "idle", `${viewers} viewer${viewers > 1 ? "s" : ""}`));
}
function render() {
  const map = $("map"), dbox = $("diffs");
  for (const [k, c] of cols) if (!files.has(k)) { c.remove(); cols.delete(k); }
  for (const [k, d] of diffs) if (!files.has(k)) { d.remove(); diffs.delete(k); }
  for (const k of order) {
    const f = files.get(k);
    let c = cols.get(k);
    if (!c) { c = el("div", "col"); c.append(el("div", null, k), document.createElement("canvas")); c.title = k; cols.set(k, c); }
    map.append(c);
    let d = diffs.get(k);
    if (!d) { d = el("details"); d.open = true; d.append(el("summary", null, k), el("pre")); diffs.set(k, d); }
    if (d.shown !== f.diff) { d.shown = f.diff; showDiff(d.lastChild, f.diff); }
    d.hidden = !f.diff; dbox.append(d);
  }
  const none = order.every(k => !files.get(k).diff);
  if (none && !$("nodiff")) dbox.prepend(Object.assign(el("div", "none", "no changes"), { id: "nodiff" }));
  if (!none && $("nodiff")) $("nodiff").remove();
  draw(); diagrams();
}
function showDiff(pre, text) {
  pre.replaceChildren();
  for (const line of text.split("\n")) {
    const c = line.startsWith("@@") ? "hunk" : line.startsWith("+++") || line.startsWith("---") ? null : line[0] === "+" ? "add" : line[0] === "-" ? "del" : null;
    pre.append(el("span", c, line + "\n"));
  }
}
function draw() {
  const now = Date.now() / 1000 - skew;
  for (const [k, c] of cols) {
    const f = files.get(k), cv = c.lastChild, n = Math.max(f.lines, 1), H = Math.min(n * 3, 900), h = H / n;
    if (cv.height !== H) { cv.width = 120; cv.height = H; }
    const g = cv.getContext("2d"); g.clearRect(0, 0, 120, H); g.fillStyle = "#3a4250";
    f.shape.forEach(([ind, len], i) => { if (len > ind) g.fillRect(ind, i * h, len - ind, Math.max(h - (h >= 3 ? 1 : 0), 1)); });
    for (const [i, t] of f.heat) {
      const a = 1 - (now - t) / CONF.fade;
      if (a > 0) { g.fillStyle = `rgba(226,230,238,${(0.9 * a).toFixed(3)})`; g.fillRect(0, i * h, 120, Math.max(h, 1)); }
    }
  }
}
setInterval(() => { draw(); showAgents(); }, 500);
function loadMermaid() {
  if (!mermaidP) mermaidP = new Promise((ok, no) => {
    const s = document.createElement("script"); s.src = CONF.mermaid; s.onload = ok; s.onerror = () => no(new Error("could not load " + CONF.mermaid));
    document.head.append(s);
  }).then(() => { mermaid.initialize({ startOnLoad: false, securityLevel: "strict", theme: "dark" }); });
  return mermaidP;
}
async function diagrams() {
  const want = [];
  for (const k of order) files.get(k).mermaid.forEach((src, i) => want.push([`${k}#${i + 1}`, src]));
  $("dgh").hidden = !want.length;
  const box = $("diagrams"), keys = new Set(want.map(w => w[0]));
  for (const [k, d] of drawn) if (!keys.has(k)) { d.box.remove(); drawn.delete(k); }
  if (!want.length) return;
  for (const [k] of want) if (!drawn.has(k)) { const b = el("div", "diagram"); b.append(el("div", null, k), el("div")); drawn.set(k, { box: b, src: null }); }
  for (const [k] of want) box.append(drawn.get(k).box);
  try { await loadMermaid(); } catch (e) { for (const [k] of want) drawn.get(k).box.lastChild.replaceChildren(el("div", "err", e.message)); return; }
  for (const [k, src] of want) {
    const d = drawn.get(k);
    if (!d || d.src === src) continue;
    d.src = src;
    try { const { svg } = await mermaid.render("kv" + (++dn), src); if (d.src === src) d.box.lastChild.innerHTML = svg; }
    catch (e) { d.box.lastChild.replaceChildren(el("div", "err", String(e.message || e))); }
  }
}
</script></body></html>
"""


def handler(view, token, mermaid_path, conf):
    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def refuse(self, code, text):
            body = (text + "\n").encode()
            self.send_response(code)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            host = (self.headers.get("Host") or "").rsplit(":", 1)[0]
            if host not in ("127.0.0.1", "localhost"):
                return self.refuse(403, "only 127.0.0.1 or localhost")
            path, _, qs = self.path.partition("?")
            given = dict(p.split("=", 1) for p in qs.split("&") if "=" in p).get("t", "")
            if not hmac.compare_digest(given.encode(), token.encode()):
                return self.refuse(403, "the URL needs the token kiri_view.py printed")
            if path == "/":
                nonce = secrets.token_urlsafe(12)
                body = PAGE.replace("__NONCE__", nonce).replace("__CONF__", json.dumps(conf).replace("</", "<\\/")).encode()
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(body)))
                self.common(nonce)
                self.wfile.write(body)
            elif path == "/events":
                self.events()
            elif path == "/mermaid.js" and mermaid_path:
                body = open(mermaid_path, "rb").read()
                self.send_response(200)
                self.send_header("Content-Type", "text/javascript; charset=utf-8")
                self.send_header("Content-Length", str(len(body)))
                self.common()
                self.wfile.write(body)
            else:
                self.refuse(404, "not found")

        def common(self, nonce=None):
            self.send_header("Cache-Control", "no-store")
            # The token is in the URL: never tell another site the URL.
            self.send_header("Referrer-Policy", "no-referrer")
            self.send_header("X-Content-Type-Options", "nosniff")
            if nonce:
                src = "'self'" if mermaid_path else MERMAID_CDN
                self.send_header("Content-Security-Policy", f"default-src 'none'; script-src 'nonce-{nonce}' {src}; "
                                 "style-src 'unsafe-inline'; img-src data:; font-src data:; connect-src 'self'")
            self.end_headers()

        def events(self):
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream; charset=utf-8")
            self.common()
            q = view.listen()
            try:
                while True:
                    try:
                        event, data = q.get(timeout=15)
                        self.wfile.write(f"event: {event}\ndata: {json.dumps(data, ensure_ascii=False)}\n\n".encode())
                    except queue.Empty:
                        event = None
                        self.wfile.write(b": still here\n\n")
                    self.wfile.flush()
                    if event == "gone":
                        return
            except OSError:
                pass
            finally:
                view.leave(q)

    return Handler


def main(argv=None):
    ap = argparse.ArgumentParser(description="Show the fog of a kiri session in the browser (#71).")
    ap.add_argument("--socket", help="the session's socket (default: the `kiri --listen` session working in this directory)")
    ap.add_argument("--port", type=int, default=0, help="port on 127.0.0.1 (default: a free one)")
    ap.add_argument("--open", action="store_true", help="open the page in the browser")
    ap.add_argument("--mermaid", metavar="PATH", help="a local mermaid.min.js to use instead of the CDN")
    args = ap.parse_args(argv)
    sock = args.socket or find_session(os.getcwd())
    if not sock:
        sys.exit("no `kiri --listen` session works in this directory: start one, or give --socket")
    if args.mermaid and not os.path.isfile(args.mermaid):
        sys.exit(f"no such file: {args.mermaid}")
    try:
        sess = Session(sock)
        sess.call("hello", name="kiri view", role="viewer")
        view = View(sess, sess.call("state").get("cwd") or os.getcwd())
        view.start()
    except (OSError, Gone) as e:
        sys.exit(f"cannot reach kiri at {sock}: {str(e) or 'it closed the connection'}")
    token = secrets.token_urlsafe(24)
    conf = {"fade": FADE, "mermaid": f"mermaid.js?t={token}" if args.mermaid else MERMAID_CDN}
    server = http.server.ThreadingHTTPServer(("127.0.0.1", args.port), handler(view, token, args.mermaid, conf))
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_address[1]}/?t={token}"
    print(url, flush=True)
    if args.open:
        webbrowser.open(url)
    try:
        view.run()
    except Gone:
        with view.lock:
            view.send("gone", {})
        time.sleep(0.3)
        print("kiri closed the session", file=sys.stderr)
    except KeyboardInterrupt:
        pass
    server.shutdown()


if __name__ == "__main__":
    main()

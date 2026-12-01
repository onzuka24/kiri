#!/usr/bin/env python3
"""Lookouts: programs that live in a kiri session with one purpose (#102;
ghosts until #188).

    python3 tools/kiri_lookout.py check [--socket SOCK] [--cmd CMD] [--quiet S]
    python3 tools/kiri_lookout.py review [--socket SOCK] [--cmd CMD] [--min-lines N] [--budget USD]
    python3 tools/kiri_lookout.py watch [--socket SOCK] [--idle S] [--every S]

A lookout joins a `kiri --listen` session (the one of `--socket`, else the one
working in this directory, found as plugin/kiri_mcp.py finds it) with the
role `lookout`: it is not counted as an agent, and kiri refuses every request
of it that could change something. It never writes; it tells what it finds
with `report`, a list of problems that replaces the one before and goes when
the lookout does. The hub's window (hub/, #149) shows the lists at its top, and the `agents`
answer carries them (`report` on each lookout's row).

`check` (stage 1): when no buffer has changed for `--quiet` seconds (5), and
some buffer's version moved since the last check, it brings a git worktree
of its own (made at start, detached at HEAD, removed at the end) to what the
working tree is now, with the unsaved buffers of kiri on top, and runs
`--cmd` there (`cargo check --message-format short`). The lines
`file:line:col: text` of its output are the problems, with the worktree's
paths turned back into the working tree's. Only the files that differ from
what the worktree holds are written, so the build stays incremental; cargo
builds into a directory of the lookout's (CARGO_TARGET_DIR), not into target/.
Changes that come while it checks are checked once it is done.

`review` (stage 2): does what `check` does, and when the check passes and
the change since its last look is `--min-lines` (20) lines or more, it has
Claude Code (`claude -p`, `--model`, sonnet) read the change and what is
around it in the worktree, with nothing but Read, Grep and Glob, to find
what a build cannot: callers, tests, README, CLAUDE.md or help still saying
the old thing, a name renamed in one place only, and what the project's
`.kiri/lookout.md` asks for (read from the working tree at each look). Its
answer comes back as the same list of problems (`--json-schema`), after the
check's. The change is measured against what it looked at last (at the
start: HEAD), so a commit in between counts too. One look may spend
`--max-usd` (1.00), and the lookout stops looking once it has spent
`--budget` (5.00). A problem it found stays on the list until its file
changes or the next look.

`watch` (stage 3): looks at the agents and the deep fog when they change and
every `--every` seconds, and tells of an agent quiet for `--idle` seconds
(120) while there is a deep fog, of a fog left with nobody in it (`[fog 0]`),
and of two or more agents at one file now. It does not look at who changed
which line (#49).

Only the standard library is used; nothing is added to kiri, and kiri is the
same as before while no lookout runs.
"""
import argparse, collections, difflib, json, os, queue, re, shlex, shutil, signal, subprocess, sys, tempfile, threading, time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "plugin"))
from kiri_mcp import connect_unix, find_session  # noqa: E402

REPORT_MAX = 1000       # what kiri takes in one report
LINE = re.compile(r"^(?P<file>[^\s:][^:]*):(?P<line>\d+):(?:(?P<col>\d+):)?\s*(?P<text>.*\S)")
LEVEL = re.compile(r"^(?P<level>error|warning|note|help)(?:\[(?P<code>[^\]]+)\])?:\s*")
SEVERITY = {"error": "error", "warning": "warning", "note": "info", "help": "info"}
DIFF_MAX = 3000         # lines of the change given to Claude in one look
# What Claude answers with (`claude -p --json-schema`).
REVIEW_SCHEMA = {
    "type": "object",
    "properties": {"items": {"type": "array", "items": {
        "type": "object",
        "properties": {
            "path": {"type": "string"},
            "line": {"type": "integer"},
            "severity": {"type": "string", "enum": ["error", "warning", "info"]},
            "text": {"type": "string"},
        },
        "required": ["text"],
    }}},
    "required": ["items"],
}
REVIEW_PROMPT = """\
You are a lookout in a kiri editor session: you look at a project that people and agents are editing now, and tell \
what does not fit together. You change nothing and run nothing.

The current directory holds the project as it is now, unsaved editor buffers included. It builds, and its checks \
pass. Below is what changed since the last look. Find what this change left inconsistent that a build cannot see: \
callers, other code, tests, the README, docs, CLAUDE.md, help or comments that still say the old thing; a name \
renamed or removed in one place and still used in another; a change done in one place and not in its twin. Read \
the files around the change (Read, Grep, Glob) before you say anything. Do not report style, taste, ideas for \
more work, or anything you have not seen in a file.

Answer with the list of problems, empty when there are none. For each: `path` relative to the current \
directory, `line` (from 1) where it should change, `severity` (error: wrong or broken; warning: stale or \
misleading; info: worth a look), and `text`: one sentence, what is wrong and with what.{project}{more}

{diff}"""
# What the project adds to what to look for, or takes from it (#188): read by
# the lookout agent of the plugin too.
PROJECT = os.path.join(".kiri", "lookout.md")
PROJECT_MAX = 20000


def project_says(root):
    """The project's `.kiri/lookout.md`, as a part of the prompt; "" when
    it has none."""
    data = read(os.path.join(root, PROJECT))
    text = (data or b"")[:PROJECT_MAX].decode(errors="replace").strip()
    return ("\n\nThis project says what to look for besides, or not to look for, in .kiri/lookout.md; where it "
            f"differs from the above, it comes first:\n\n{text}") if text else ""


class Gone(Exception):
    """kiri closed the session."""


class Session:
    """One connection to kiri's socket. A thread reads every line; answers
    go to `call`, notifications wait for `next`. (It was tools/kiri_view.py's,
    the window in the browser that the hub replaced: #149.)"""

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


def say(*args):
    print("lookout:", *args, flush=True)


def git(root, *args, data=None, check=True):
    r = subprocess.run(["git", "-C", root, *args], input=data, capture_output=True)
    if check and r.returncode:
        raise RuntimeError(f"git {' '.join(args)}: {r.stderr.decode(errors='replace').strip()}")
    return r.stdout


def read(path):
    try:
        with open(path, "rb") as f:
            return f.read()
    except (FileNotFoundError, IsADirectoryError, NotADirectoryError):
        return None


def home(path, here, wt, root, cwd):
    """A path the worktree's programs gave (relative to `here`) as the
    working tree's: relative to the session's directory when it is in it."""
    path = os.path.normpath(os.path.join(here, path))
    for top in (wt, os.path.realpath(wt)):
        if path == top or path.startswith(top + os.sep):
            path = root + path[len(top):]
            break
    rel = os.path.relpath(path, cwd)
    return path if rel.startswith("..") else rel


def problems(output, here, wt, root, cwd):
    """The problems in a command's output: `file:line:col: text` lines, the
    file given back as the working tree's (relative to the session's
    directory when it is in it)."""
    out, seen = [], set()
    for line in output.splitlines():
        m = LINE.match(line)
        if not m:
            continue
        path = home(m["file"], here, wt, root, cwd)
        text, severity = m["text"], "error"
        lv = LEVEL.match(text)
        if lv:
            severity = SEVERITY[lv["level"]]
            text = (f"{lv['code']}: " if lv["code"] else "") + text[lv.end():]
        item = {"path": path, "line": int(m["line"]) or None, "col": int(m["col"]) if m["col"] and int(m["col"]) else None,
                "severity": severity, "text": text}
        key = tuple(item.values())
        if key not in seen:
            seen.add(key)
            out.append(item)
    return out[:REPORT_MAX]


class Check:
    """The lookout that builds what is there now, unsaved buffers included."""

    def __init__(self, sess, args):
        self.sess, self.args = sess, args
        self.cwd = os.path.realpath(sess.call("state").get("cwd") or os.getcwd())
        self.root = git(self.cwd, "rev-parse", "--show-toplevel").decode().strip()
        self.root = os.path.realpath(self.root)
        self.tmp = tempfile.mkdtemp(prefix="kiri-lookout-")
        self.wt = os.path.join(self.tmp, "tree")
        self.target = args.target_dir or os.path.join(self.tmp, "target")
        self.head = None
        self.laid = set()       # paths (from the top) the worktree holds unlike HEAD

    def start(self):
        git(self.root, "worktree", "prune", check=False)
        git(self.root, "worktree", "add", "--detach", "--quiet", self.wt, "HEAD")
        self.head = git(self.wt, "rev-parse", "HEAD").decode().strip()
        say(f"a worktree of its own at {self.wt}")

    def close(self):
        if os.path.isdir(self.wt):
            git(self.root, "worktree", "remove", "--force", self.wt, check=False)
        git(self.root, "worktree", "prune", check=False)
        shutil.rmtree(self.tmp, ignore_errors=True)

    def sync(self, st):
        """Bring the worktree to the working tree now, with kiri's modified
        buffers on top; write only what differs. How many files came from
        kiri, and how many were written."""
        head = git(self.root, "rev-parse", "HEAD").decode().strip()
        if head != self.head:
            # Someone committed: start from the new HEAD.
            git(self.wt, "reset", "--quiet", "--hard", head)
            git(self.wt, "clean", "-fdq")
            self.head, self.laid = head, set()
        want = {}
        dirty = git(self.root, "diff", "HEAD", "--no-renames", "--name-only", "-z").split(b"\0")
        dirty += git(self.root, "ls-files", "--others", "--exclude-standard", "-z").split(b"\0")
        for p in filter(None, dirty):
            p = os.fsdecode(p)
            want[p] = read(os.path.join(self.root, p))
        bufs = 0
        for b in st.get("buffers", []):
            if not (b.get("path") and b.get("modified")):
                continue
            full = os.path.realpath(os.path.join(self.cwd, b["path"]))
            rel = os.path.relpath(full, self.root)
            if rel.startswith(".."):
                continue
            try:
                text = self.sess.call("get_text", path=b["path"])["text"]
            except RuntimeError:
                continue
            want[rel] = (text + "\n" if text else "").encode()
            bufs += 1
        laid = set(want)
        for p in self.laid - laid:
            # Back to what HEAD has.
            r = subprocess.run(["git", "-C", self.wt, "show", f"HEAD:{p}"], capture_output=True)
            want[p] = r.stdout if r.returncode == 0 else None
        wrote = 0
        for p, data in want.items():
            dst = os.path.join(self.wt, p)
            if read(dst) == data:
                continue
            wrote += 1
            if data is None:
                try:
                    os.remove(dst)
                except OSError:
                    pass
            else:
                os.makedirs(os.path.dirname(dst), exist_ok=True)
                with open(dst, "wb") as f:
                    f.write(data)
        self.laid = laid
        return bufs, wrote

    def run(self, st):
        bufs, wrote = self.sync(st)
        here = os.path.join(self.wt, os.path.relpath(self.cwd, self.root))
        say(f"checking ({bufs} unsaved in kiri, {wrote} written): {self.args.cmd}")
        os.makedirs(here, exist_ok=True)
        env = dict(os.environ, CARGO_TARGET_DIR=self.target)
        t = time.time()
        p = subprocess.Popen(self.args.cmd, shell=True, cwd=here, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                             stdin=subprocess.DEVNULL, text=True, errors="replace")
        lines = []
        try:
            for line in p.stdout:
                print(line, end="", flush=True)
                lines.append(line)
            code = p.wait()
        finally:
            if p.poll() is None:
                p.kill()
        items = problems("".join(lines), here, self.wt, self.root, self.cwd)
        if code and not items:
            last = next((x.strip() for x in reversed(lines) if x.strip()), "")
            items = [{"path": None, "line": None, "col": None, "severity": "error",
                      "text": f"{self.args.cmd} failed (exit {code})" + (f": {last}" if last else "")}]
        say(f"{len(items) or 'no'} problem{'' if len(items) == 1 else 's'} ({time.time() - t:.1f}s)")
        return items

    def loop(self):
        """Check once at the start, then whenever the buffers have been quiet
        for `--quiet` seconds after a change."""
        checked, pending, last = None, True, 0.0
        while True:
            now = time.time()
            msg = self.sess.next(last + self.args.quiet - now if pending else 1.0)
            if msg and msg.get("method") == "changed":
                pending, last = True, time.time()
                continue
            if pending and time.time() >= last + self.args.quiet:
                pending = False
                st = self.sess.call("state")
                key = sorted((b.get("path") or "", b.get("version"), b.get("modified")) for b in st.get("buffers", []))
                if key != checked:
                    items = self.run(st)
                    checked = key
                    self.sess.call("report", items=items)


class Review(Check):
    """Stage 2: the check, then, when it passes and enough has changed since
    the last look, Claude Code reads the change and what is around it."""

    def __init__(self, sess, args):
        super().__init__(sess, args)
        self.seen_head = None   # HEAD at the last look
        self.looked = {}        # path (from the top) -> its bytes at the last look (None: no file)
        self.found = []         # (problem, its file from the top or None, the file's bytes when found)
        self.spent = 0.0

    def start(self):
        super().start()
        self.seen_head = self.head

    def then(self, p):
        """File `p` (from the top) as it was at the last look; None: none."""
        if p in self.looked:
            return self.looked[p]
        r = subprocess.run(["git", "-C", self.wt, "show", f"{self.seen_head}:{p}"], capture_output=True)
        return r.stdout if r.returncode == 0 else None

    def change(self):
        """What changed since the last look, in the worktree as the check
        left it: the paths that may have, the unified diff's lines, and how
        many lines it adds and removes."""
        paths = set(self.laid) | set(self.looked)
        if self.head != self.seen_head:
            moved = git(self.wt, "diff", "--no-renames", "--name-only", "-z", self.seen_head, self.head).split(b"\0")
            paths |= {os.fsdecode(p) for p in moved if p}
        lines, size = [], 0
        for p in sorted(paths):
            a, b = self.then(p), read(os.path.join(self.wt, p))
            if a == b:
                continue
            try:
                old = (a or b"").decode().splitlines(keepends=True)
                new = (b or b"").decode().splitlines(keepends=True)
            except UnicodeDecodeError:
                lines.append(f"Binary file {p} changed\n")
                size += 1
                continue
            d = list(difflib.unified_diff(old, new, f"a/{p}" if a is not None else "/dev/null",
                                          f"b/{p}" if b is not None else "/dev/null"))
            size += sum(1 for x in d[2:] if x[:1] in "+-")
            lines.extend(x if x.endswith("\n") else x + "\n\\ No newline at end of file\n" for x in d)
        return paths, lines, size

    def kept(self):
        """What the looks found, but for the problems whose file changed."""
        return [it for it, p, data in self.found if p is None or read(os.path.join(self.wt, p)) == data]

    def run(self, st):
        items = super().run(st)
        if not any(i["severity"] == "error" for i in items):
            self.look()
        return (items + self.kept())[:REPORT_MAX]

    def look(self):
        paths, lines, size = self.change()
        if size < self.args.min_lines:
            if size:
                say(f"review: {size} line{'' if size == 1 else 's'} changed since the last look; it looks at {self.args.min_lines}")
            return
        left = self.args.budget - self.spent
        if left <= 0:
            say(f"review: the budget (${self.args.budget:.2f}) is spent: no more looks")
            return
        more = ""
        if len(lines) > DIFF_MAX:
            more = f"\n\nThe change is {len(lines)} lines long; here are the first {DIFF_MAX}. Read the files for the rest."
            lines = lines[:DIFF_MAX]
        cap = min(self.args.max_usd, left)
        cmd = [self.args.claude, "-p", "--output-format", "json", "--json-schema", json.dumps(REVIEW_SCHEMA),
               "--tools", "Read,Grep,Glob", "--allowedTools", "Read,Grep,Glob", "--strict-mcp-config",
               "--max-budget-usd", f"{cap:.2f}"]
        if self.args.model:
            cmd += ["--model", self.args.model]
        # Run as no session's: the kiri plugin's hooks find no kiri from the
        # worktree, so this Claude is not shown as one of the agents.
        env = {k: v for k, v in os.environ.items() if k not in ("KIRI_SOCKET", "KIRI_CELL", "KIRI_ROLE")}
        say(f"review: {size} lines changed since the last look; asking {self.args.claude} (up to ${cap:.2f})")
        prompt = REVIEW_PROMPT.format(project=project_says(self.root), more=more, diff="".join(lines))
        t, out, why = time.time(), None, None
        try:
            r = subprocess.run(cmd, input=prompt, cwd=self.wt, env=env,
                               capture_output=True, text=True, errors="replace", timeout=self.args.review_timeout)
            out = json.loads(r.stdout)
            if not isinstance(out, dict):
                raise ValueError("not an object")
        except subprocess.TimeoutExpired:
            why = f"no answer in {self.args.review_timeout:g}s"
        except OSError as e:
            why = f"cannot run {self.args.claude}: {e}"
        except ValueError:
            last = next((x.strip() for x in reversed((r.stderr or r.stdout).splitlines()) if x.strip()), "")
            why = f"{self.args.claude} failed (exit {r.returncode})" + (f": {last}" if last else "")
        # Looked at, answered or not: the same change is not paid for twice.
        self.seen_head = self.head
        self.looked = {p: read(os.path.join(self.wt, p)) for p in paths}
        if out is not None:
            self.spent += float(out.get("total_cost_usd") or 0)
            got = out.get("structured_output")
            if out.get("is_error") or not isinstance(got, dict) or not isinstance(got.get("items"), list):
                why = f"{self.args.claude} gave no list ({out.get('subtype') or 'no result'})"
        if why:
            say(f"review: {why}")
            self.found = [({"path": None, "line": None, "col": None, "severity": "warning", "text": f"review: {why}"}, None, None)]
            return
        self.found = []
        for it in got["items"][:REPORT_MAX]:
            if not isinstance(it, dict) or not str(it.get("text") or "").strip():
                continue
            top = None
            if it.get("path"):
                top = os.path.relpath(os.path.normpath(os.path.join(self.wt, str(it["path"]))), self.wt)
            line = it.get("line")
            item = {"path": home(top, self.wt, self.wt, self.root, self.cwd) if top else None,
                    "line": line if isinstance(line, int) and line > 0 else None, "col": None,
                    "severity": it.get("severity") if it.get("severity") in ("error", "warning", "info") else "warning",
                    "text": str(it["text"]).strip()}
            inside = top is not None and not top.startswith("..")
            self.found.append((item, top if inside else None, read(os.path.join(self.wt, top)) if inside else None))
            say(f"{item['path'] or '-'}:{item['line'] or '-'}: {item['text']}")
        n = len(self.found)
        say(f"review: {n or 'no'} problem{'' if n == 1 else 's'} (${float(out.get('total_cost_usd') or 0):.2f}, "
            f"{time.time() - t:.0f}s; ${self.spent:.2f} of ${self.args.budget:.2f} spent)")


class Watch:
    """The lookout that looks at the agents and the fog."""

    def __init__(self, sess, args):
        self.sess, self.args = sess, args
        self.sent = None

    def look(self):
        agents = [a for a in self.sess.call("agents")["agents"] if a.get("role") == "agent"]
        fog = self.sess.call("fog")
        items = []
        if fog.get("deepfog"):
            if fog.get("members") == 0:
                items.append({"severity": "warning", "text": "a deep fog is left with nobody in it: clear it (:set nodeepfog) or join it"})
            for a in agents:
                idle = a.get("idle_s")
                if a.get("connection") is not None and idle is not None and idle >= self.args.idle:
                    who = a.get("name") or f"#{a['connection']}"
                    wait = " (waiting for the person)" if a.get("state") in ("permission", "reply") else ""
                    items.append({"path": a.get("file"), "severity": "warning",
                                  "text": f"{who} has been quiet for {int(idle // 60)}m{int(idle % 60):02d}s in the deep fog{wait}"})
        at = {}
        for a in agents:
            if a.get("connection") is not None and a.get("file"):
                at.setdefault(a["file"], []).append(a.get("name") or f"#{a['connection']}")
        for f, who in sorted(at.items()):
            if len(who) > 1:
                items.append({"path": f, "severity": "info", "text": f"{len(who)} agents at this file now: {', '.join(who)}"})
        return items

    def loop(self):
        due = 0.0
        while True:
            msg = self.sess.next(due - time.time())
            if msg and msg.get("method") == "changed":
                continue
            if msg or time.time() >= due:
                items = self.look()
                if items != self.sent:
                    for it in items:
                        say(f"{it.get('path') or '-'}: {it['text']}")
                    if not items:
                        say("nothing to tell")
                    self.sess.call("report", items=items)
                    self.sent = items
                due = time.time() + self.args.every


def main(argv=None):
    ap = argparse.ArgumentParser(description="A lookout in a kiri session (#102): it looks, and reports what it finds.")
    ap.add_argument("purpose", choices=["check", "review", "watch"])
    ap.add_argument("--socket", help="the session's socket (default: the `kiri --listen` session working in this directory)")
    ap.add_argument("--name", help="the name the lookout gives (default: its purpose)")
    ap.add_argument("--cmd", default="cargo check --message-format short", help="check: what to run in the worktree")
    ap.add_argument("--quiet", type=float, default=5.0, help="check: seconds without a change before checking")
    ap.add_argument("--target-dir", help="check: CARGO_TARGET_DIR (default: one of the lookout's, removed at the end)")
    ap.add_argument("--min-lines", type=int, default=20, help="review: lines changed since the last look before looking again")
    ap.add_argument("--max-usd", type=float, default=1.0, help="review: dollars one look may spend")
    ap.add_argument("--budget", type=float, default=5.0, help="review: dollars the lookout spends at most, then looks no more")
    ap.add_argument("--model", default="sonnet", help="review: the model Claude Code uses (empty: its default)")
    ap.add_argument("--claude", default="claude", help="review: the Claude Code to run")
    ap.add_argument("--review-timeout", type=float, default=600.0, help="review: seconds one look may take")
    ap.add_argument("--idle", type=float, default=120.0, help="watch: seconds an agent may be quiet in the deep fog")
    ap.add_argument("--every", type=float, default=5.0, help="watch: seconds between looks")
    args = ap.parse_args(argv)
    sock = args.socket or find_session(os.getcwd())
    if not sock:
        sys.exit("no `kiri --listen` session works in this directory: start one, or give --socket")
    # Ended by a signal (the Ghostty cell closing): still clean up.
    for s in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(s, lambda *_: sys.exit(0))
    try:
        sess = Session(sock)
        try:
            sess.call("hello", name=args.name or args.purpose, role="lookout")
        except RuntimeError:
            # A kiri from before #188 calls the lookout a ghost.
            sess.call("hello", name=args.name or args.purpose, role="ghost")
        sess.call("subscribe")
        lookout = {"check": Check, "review": Review, "watch": Watch}[args.purpose](sess, args)
    except (OSError, Gone) as e:
        sys.exit(f"cannot reach kiri at {sock}: {str(e) or 'it closed the connection'}")
    except RuntimeError as e:
        sys.exit(f"lookout: {e}")
    say(f"{args.purpose} in {sock}" + (f" ({shlex.quote(args.cmd)})" if isinstance(lookout, Check) else ""))
    try:
        if isinstance(lookout, Check):
            lookout.start()
        lookout.loop()
    except Gone:
        say("kiri closed the session")
    except KeyboardInterrupt:
        pass
    except RuntimeError as e:
        say(e)
    finally:
        if isinstance(lookout, Check):
            lookout.close()


if __name__ == "__main__":
    main()

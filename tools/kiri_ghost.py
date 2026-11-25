#!/usr/bin/env python3
"""Ghosts: programs that live in a kiri session with one purpose (#102).

    python3 tools/kiri_ghost.py check [--socket SOCK] [--cmd CMD] [--quiet S]
    python3 tools/kiri_ghost.py watch [--socket SOCK] [--idle S] [--every S]

A ghost joins a `kiri --listen` session (the one of `--socket`, else the one
working in this directory, found as plugin/kiri_mcp.py finds it) with the
role `ghost`: it is not counted as an agent, and kiri refuses every request
of it that could change something. It never writes; it tells what it finds
with `report`, a list of problems that replaces the one before and goes when
the ghost does. kiri_view.py shows the lists at its top, and the `agents`
answer carries them (`report` on each ghost's row).

`check` (stage 1): when no buffer has changed for `--quiet` seconds (5), and
some buffer's version moved since the last check, it brings a git worktree
of its own (made at start, detached at HEAD, removed at the end) to what the
working tree is now, with the unsaved buffers of kiri on top, and runs
`--cmd` there (`cargo check --message-format short`). The lines
`file:line:col: text` of its output are the problems, with the worktree's
paths turned back into the working tree's. Only the files that differ from
what the worktree holds are written, so the build stays incremental; cargo
builds into a directory of the ghost's (CARGO_TARGET_DIR), not into target/.
Changes that come while it checks are checked once it is done.

`watch` (stage 3): looks at the agents and the deep fog when they change and
every `--every` seconds, and tells of an agent quiet for `--idle` seconds
(120) while there is a deep fog, of a fog left with nobody in it (`[fog 0]`),
and of two or more agents at one file now. It does not look at who changed
which line (#49).

Only the standard library is used; nothing is added to kiri, and kiri is the
same as before while no ghost runs.
"""
import argparse, os, re, shlex, shutil, signal, subprocess, sys, tempfile, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from kiri_view import Gone, Session, find_session  # noqa: E402

REPORT_MAX = 1000       # what kiri takes in one report
LINE = re.compile(r"^(?P<file>[^\s:][^:]*):(?P<line>\d+):(?:(?P<col>\d+):)?\s*(?P<text>.*\S)")
LEVEL = re.compile(r"^(?P<level>error|warning|note|help)(?:\[(?P<code>[^\]]+)\])?:\s*")
SEVERITY = {"error": "error", "warning": "warning", "note": "info", "help": "info"}


def say(*args):
    print("ghost:", *args, flush=True)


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


def problems(output, here, wt, root, cwd):
    """The problems in a command's output: `file:line:col: text` lines, the
    file given back as the working tree's (relative to the session's
    directory when it is in it)."""
    out, seen = [], set()
    real_wt = os.path.realpath(wt)
    for line in output.splitlines():
        m = LINE.match(line)
        if not m:
            continue
        path = os.path.normpath(os.path.join(here, m["file"]))
        for top in (wt, real_wt):
            if path == top or path.startswith(top + os.sep):
                path = root + path[len(top):]
                break
        rel = os.path.relpath(path, cwd)
        path = path if rel.startswith("..") else rel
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
    """The ghost that builds what is there now, unsaved buffers included."""

    def __init__(self, sess, args):
        self.sess, self.args = sess, args
        self.cwd = os.path.realpath(sess.call("state").get("cwd") or os.getcwd())
        self.root = git(self.cwd, "rev-parse", "--show-toplevel").decode().strip()
        self.root = os.path.realpath(self.root)
        self.tmp = tempfile.mkdtemp(prefix="kiri-ghost-")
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


class Watch:
    """The ghost that looks at the agents and the fog."""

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
    ap = argparse.ArgumentParser(description="A ghost in a kiri session (#102): it looks, and reports what it finds.")
    ap.add_argument("purpose", choices=["check", "watch"])
    ap.add_argument("--socket", help="the session's socket (default: the `kiri --listen` session working in this directory)")
    ap.add_argument("--name", help="the name the ghost gives (default: its purpose)")
    ap.add_argument("--cmd", default="cargo check --message-format short", help="check: what to run in the worktree")
    ap.add_argument("--quiet", type=float, default=5.0, help="check: seconds without a change before checking")
    ap.add_argument("--target-dir", help="check: CARGO_TARGET_DIR (default: one of the ghost's, removed at the end)")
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
        sess.call("hello", name=args.name or args.purpose, role="ghost")
        sess.call("subscribe")
        ghost = (Check if args.purpose == "check" else Watch)(sess, args)
    except (OSError, Gone) as e:
        sys.exit(f"cannot reach kiri at {sock}: {str(e) or 'it closed the connection'}")
    except RuntimeError as e:
        sys.exit(f"ghost: {e}")
    say(f"{args.purpose} in {sock}" + (f" ({shlex.quote(args.cmd)})" if args.purpose == "check" else ""))
    try:
        if isinstance(ghost, Check):
            ghost.start()
        ghost.loop()
    except Gone:
        say("kiri closed the session")
    except KeyboardInterrupt:
        pass
    except RuntimeError as e:
        say(e)
    finally:
        if isinstance(ghost, Check):
            ghost.close()


if __name__ == "__main__":
    main()

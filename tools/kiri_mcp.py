#!/usr/bin/env python3
"""MCP bridge: lets an AI agent (Claude Code and others) edit through kiri.

kiri speaks its own JSON-lines RPC; agents call tools over MCP (Model Context
Protocol). This program sits between them: an MCP server on stdin/stdout that
turns each tool call into RPC calls. Only the standard library is used.

Two ways to reach an editor:

    python3 tools/kiri_mcp.py --socket /tmp/k.sock
        Join a session someone is looking at (`kiri --listen /tmp/k.sock`).
        Several agents can connect to the same session; the person at the
        screen sees their edits arrive and can type too.

    python3 tools/kiri_mcp.py --embed target/release/kiri
        Start a private `kiri --embed` with no screen (one agent on its own).

Register it with Claude Code:

    claude mcp add kiri -- python3 /path/to/tools/kiri_mcp.py --socket /tmp/k.sock

The tools (lines are numbered from 1, as editors show them):

    kiri_list_buffers   the files open in the session, with their versions
    kiri_read           read a file, or some of its lines, with line numbers
    kiri_replace        replace a piece of text that occurs once in the file
    kiri_edit           replace a range of lines, saying what they held
    kiri_insert         insert lines before a line
    kiri_search         find a regular expression in a file
    kiri_save           write a file to disk
    kiri_wait_changes   wait until someone changes a file (--socket only)

Edits never clobber someone else's work: `kiri_replace` and `kiri_edit` go in
only if the text they replace is still what the caller read. If it is not,
the answer says what is there now, and the caller decides again.
"""
import argparse, json, os, socket, subprocess, sys, time

PROTOCOL = "2025-06-18"

TOOLS = [
    {
        "name": "kiri_list_buffers",
        "description": "List the files open in the shared kiri editor session: path, version (goes up with every change) and whether there are unsaved changes.",
        "inputSchema": {"type": "object", "properties": {}, "additionalProperties": False},
    },
    {
        "name": "kiri_read",
        "description": (
            "Read a file through the shared kiri editor session. You see what is in the editor now, including changes other agents or the "
            "user have made and not saved yet. Lines come back numbered from 1. A file that is not open is opened in the background."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file."},
                "start_line": {"type": "integer", "description": "First line to read (from 1). Default: 1."},
                "end_line": {"type": "integer", "description": "Last line to read, inclusive. Default: the last line."},
            },
            "required": ["path"],
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_replace",
        "description": (
            "Replace one piece of text in a file with another, in the shared kiri editor session. `old_text` must be copied exactly from "
            "the file (whitespace included) and must occur exactly once: add surrounding lines if it does not. The edit goes in only if "
            "that text is still there, so it cannot overwrite what another agent changed in the meantime; if it is gone, read the file "
            "again and decide again. Other agents may be editing other parts of the same file at the same time. The file on disk changes "
            "only with kiri_save."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file."},
                "old_text": {"type": "string", "description": "The text to replace, exactly as it is in the file. Must occur once."},
                "new_text": {"type": "string", "description": "The text to put in its place (empty to delete)."},
            },
            "required": ["path", "old_text", "new_text"],
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_edit",
        "description": (
            "Replace lines start_line..end_line (inclusive, from 1) of a file in the shared kiri editor session. Pass in `expect` the "
            "text of those lines exactly as kiri_read gave it (without the line numbers). The edit goes in only if the lines still hold "
            "that text. If they do not, because another agent changed them or lines moved, the answer shows what the lines hold now: "
            "use it to decide again, there is no need to read first. Prefer kiri_replace when the text to change occurs once."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file."},
                "start_line": {"type": "integer", "description": "First line to replace (from 1)."},
                "end_line": {"type": "integer", "description": "Last line to replace, inclusive."},
                "new_text": {"type": "string", "description": "The lines to put there, separated by newlines. Empty to delete the lines."},
                "expect": {"type": "string", "description": "What those lines hold now, as read. Lines separated by newlines."},
            },
            "required": ["path", "start_line", "end_line", "new_text", "expect"],
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_insert",
        "description": (
            "Insert lines into a file in the shared kiri editor session, before line `line` (from 1). Use the number of lines plus one "
            "to append at the end, and 1 with an empty or new file. Other lines are not touched, so this never conflicts with another "
            "agent's edit; but if lines were added or removed above, `line` may no longer be where you meant: read first if unsure."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file."},
                "line": {"type": "integer", "description": "Insert before this line (from 1). Number of lines + 1 appends."},
                "text": {"type": "string", "description": "The lines to insert, separated by newlines."},
            },
            "required": ["path", "line", "text"],
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_search",
        "description": "Find a regular expression (Rust regex syntax) in a file of the shared kiri editor session. Returns the matching lines with their numbers.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file."},
                "pattern": {"type": "string", "description": "Regular expression."},
                "limit": {"type": "integer", "description": "At most this many matches. Default: 100."},
            },
            "required": ["path", "pattern"],
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_save",
        "description": "Write a file of the shared kiri editor session to disk. Until then edits are only in the editor (tests and other programs read the disk).",
        "inputSchema": {
            "type": "object",
            "properties": {"path": {"type": "string", "description": "Path of the file."}},
            "required": ["path"],
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_wait_changes",
        "description": (
            "Wait until a file in the shared kiri editor session changes (another agent or the user edits it), then say which files "
            "changed. Returns after `timeout_seconds` if nothing does. Use it to wait for someone else's part of the work."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {"timeout_seconds": {"type": "number", "description": "Give up after this long. Default: 30."}},
            "additionalProperties": False,
        },
    },
]


class ToolError(Exception):
    """A failure the agent should read and act on (not a broken bridge)."""


class Kiri:
    """A connection to kiri's JSON-lines RPC: a `--listen` socket, or the
    stdio of a `kiri --embed` started here."""

    def __init__(self, sock_path=None, embed=None):
        self.sock_path, self.embed = sock_path, embed
        self.r = self.w = self.proc = None
        self.n = 0

    def connect(self):
        if self.r:
            return
        if self.embed:
            self.proc = subprocess.Popen([self.embed, "--embed"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
            self.r, self.w = self.proc.stdout, self.proc.stdin
        else:
            s = socket.socket(socket.AF_UNIX)
            try:
                s.connect(self.sock_path)
            except OSError as e:
                raise ToolError(f"cannot reach kiri at {self.sock_path}: {e}. Is `kiri --listen {self.sock_path}` running?")
            self.sock = s
            self.r = s.makefile("r", encoding="utf-8")
            self.w = s.makefile("w", encoding="utf-8")

    def close(self):
        for f in (self.r, self.w):
            try:
                f and f.close()
            except OSError:
                pass
        self.r = self.w = None
        if self.proc:
            self.proc.kill()
            self.proc = None

    def read_message(self, timeout=None):
        """The next line from kiri as JSON; None when `timeout` passes."""
        if timeout is not None and not self.embed:
            self.sock.settimeout(timeout)
        try:
            line = self.r.readline()
        except (TimeoutError, socket.timeout):
            return None
        finally:
            if timeout is not None and not self.embed:
                self.sock.settimeout(None)
        if not line:
            self.close()
            raise ToolError("kiri closed the connection")
        return json.loads(line)

    def call(self, method, **params):
        """One RPC call. Returns `result`; raises ToolError with kiri's
        message otherwise (`.data` holds what a conflict carries)."""
        self.connect()
        self.n += 1
        try:
            self.w.write(json.dumps({"id": self.n, "method": method, "params": params}, ensure_ascii=False) + "\n")
            self.w.flush()
        except OSError as e:
            self.close()
            raise ToolError(f"lost the connection to kiri: {e}")
        while True:
            msg = self.read_message()
            if msg.get("id") == self.n:  # anything else is a notification
                break
        if "error" in msg:
            e = ToolError(msg["error"].get("message", "error"))
            e.code, e.data = msg["error"].get("code"), msg["error"].get("data")
            raise e
        return msg["result"]


def numbered(lines, first):
    """Lines with their numbers, as `kiri_read` shows them."""
    return "\n".join(f"{first + i:>6}\t{l}" for i, l in enumerate(lines))


class Bridge:
    def __init__(self, sock_path=None, embed=None):
        self.kiri = Kiri(sock_path, embed)
        self.sock_path = sock_path
        self.watch = None       # a second connection, subscribed to changes
        self.seen = {}          # path -> version when last reported

    @staticmethod
    def path(args):
        return os.path.abspath(os.path.expanduser(args["path"]))

    # ---- the tools ------------------------------------------------------

    @staticmethod
    def full(st, path):
        """A path from kiri's state as an absolute one (kiri reports paths
        as they were given to it, relative to its own directory)."""
        if not path:
            return "[No Name]"
        return os.path.normpath(os.path.join(st.get("cwd") or "", path))

    def kiri_list_buffers(self, args):
        st = self.kiri.call("state")
        rows = [f"{self.full(st, b['path'])}\tversion {b['version']}{'  (unsaved changes)' if b['modified'] else ''}" for b in st["buffers"]]
        return "\n".join(rows) + f"\n\non screen: {self.full(st, st['path'])}"

    def kiri_read(self, args):
        path = self.path(args)
        start = max(int(args.get("start_line") or 1), 1)
        params = {"path": path, "start": start - 1}
        if args.get("end_line") is not None:
            params["end"] = int(args["end_line"])
        r = self.kiri.call("get_lines", **params)
        if not r["lines"]:
            return f"{path}: no lines in that range (version {r['version']})"
        return f"{numbered(r['lines'], r['start'] + 1)}\n\n({path}, lines {r['start'] + 1}-{r['start'] + len(r['lines'])}, version {r['version']})"

    def kiri_replace(self, args):
        path, old, new = self.path(args), args["old_text"], args["new_text"]
        if old == "":
            raise ToolError("old_text is empty: use kiri_insert to add lines")
        text = self.kiri.call("get_text", path=path)["text"]
        count = text.count(old)
        if count == 0:
            raise ToolError("old_text is not in the file (it may have been changed since you read it): read the file again")
        if count > 1:
            lines = [text.count("\n", 0, i) + 1 for i in self._find_all(text, old)]
            raise ToolError(f"old_text occurs {count} times (at lines {', '.join(map(str, lines[:8]))}): add surrounding text so that it occurs once, or use kiri_edit with line numbers")
        at = text.index(old)
        start, end = self._pos(text, at), self._pos(text, at + len(old))
        try:
            r = self.kiri.call("edit", path=path, start=start, end=end, text=new, expect=old)
        except ToolError as e:
            if getattr(e, "code", None) == 409:
                raise ToolError("the text changed while this edit was on its way (someone else edited it): read the file again")
            raise
        first = start["line"] + 1
        return f"replaced at line {first} of {path} (now {r['line_count']} lines, version {r['version']})"

    @staticmethod
    def _find_all(text, s):
        i = text.find(s)
        while i >= 0:
            yield i
            i = text.find(s, i + 1)

    @staticmethod
    def _pos(text, index):
        """kiri's position (line and column in characters) of a string index."""
        line = text.count("\n", 0, index)
        return {"line": line, "col": index - (text.rfind("\n", 0, index) + 1)}

    def kiri_edit(self, args):
        path = self.path(args)
        start, end = int(args["start_line"]), int(args["end_line"])
        if start < 1 or end < start:
            raise ToolError("need 1 <= start_line <= end_line (use kiri_insert to add lines without replacing any)")
        new = args["new_text"]
        lines = [] if new == "" else new.split("\n")
        try:
            r = self.kiri.call("set_lines", path=path, start=start - 1, end=end, lines=lines, expect=args["expect"])
        except ToolError as e:
            if getattr(e, "code", None) != 409:
                raise
            d = e.data or {}
            now = numbered(d.get("lines", []), d.get("start", 0) + 1) or "(no such lines)"
            raise ToolError(
                f"conflict: lines {start}-{end} do not hold what you expect. Nothing was changed. They hold now:\n{now}\n"
                f"(the file has {d.get('line_count')} lines, version {d.get('version')}). If your text moved, find it with kiri_read or use kiri_replace."
            )
        return f"replaced lines {start}-{end} of {path} with {len(lines)} line(s) (now {r['line_count']} lines, version {r['version']})"

    def kiri_insert(self, args):
        path, line = self.path(args), int(args["line"])
        lines = args["text"].split("\n")
        text = self.kiri.call("get_text", path=path)["text"]
        count = 0 if text == "" else text.count("\n") + 1
        if line < 1 or line > count + 1:
            raise ToolError(f"line {line} is out of range: the file has {count} lines (use {count + 1} to append)")
        if count == 0:
            # An empty buffer is one empty line to the RPC: replace it.
            r = self.kiri.call("set_lines", path=path, start=0, end=1, lines=lines)
        else:
            r = self.kiri.call("set_lines", path=path, start=line - 1, end=line - 1, lines=lines)
        return f"inserted {len(lines)} line(s) before line {line} of {path} (now {r['line_count']} lines, version {r['version']})"

    def kiri_search(self, args):
        path = self.path(args)
        limit = int(args.get("limit") or 100)
        # `\v`: the rest is Rust regex syntax, not Vim's.
        r = self.kiri.call("search", path=path, pattern="\\v" + args["pattern"], limit=limit)
        if not r["matches"]:
            return "no matches"
        want = sorted({m["line"] for m in r["matches"]})
        out = []
        for l in want:
            got = self.kiri.call("get_lines", path=path, start=l, end=l + 1)["lines"]
            out.append(f"{l + 1:>6}\t{got[0] if got else ''}")
        more = f"\n(stopped at {limit} matches)" if len(r["matches"]) >= limit else ""
        return "\n".join(out) + more

    def kiri_save(self, args):
        path = self.path(args)
        self.kiri.call("save", path=path)
        return f"saved {path}"

    def kiri_wait_changes(self, args):
        if not self.sock_path:
            raise ToolError("kiri_wait_changes needs a shared session (--socket); this editor is private to you")
        timeout = float(args.get("timeout_seconds") or 30)
        if self.watch is None:
            self.watch = Kiri(self.sock_path)
            st = self.watch.call("subscribe")
            self.seen = {b["path"]: b["version"] for b in st["buffers"]}
        deadline = time.time() + timeout
        while True:
            left = deadline - time.time()
            if left <= 0:
                return f"nothing changed in {timeout:g} seconds"
            msg = self.watch.read_message(timeout=left)
            if msg is None:
                return f"nothing changed in {timeout:g} seconds"
            if msg.get("method") != "changed":
                continue
            st = msg["params"]
            now = {b["path"]: b["version"] for b in st["buffers"]}
            changed = [p for p, v in now.items() if self.seen.get(p) != v]
            self.seen = now
            if changed:
                return "changed: " + ", ".join(self.full(st, p) for p in changed)

    # ---- MCP ------------------------------------------------------------

    def handle(self, msg):
        """One JSON-RPC message from the client; the reply, or None."""
        method, mid = msg.get("method"), msg.get("id")
        if mid is None:
            return None  # a notification (`notifications/initialized`, ...)
        def ok(result):
            return {"jsonrpc": "2.0", "id": mid, "result": result}
        if method == "initialize":
            asked = (msg.get("params") or {}).get("protocolVersion")
            return ok({
                "protocolVersion": asked if isinstance(asked, str) else PROTOCOL,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "kiri", "version": "0.1.0"},
                "instructions": (
                    "These tools read and edit files through a kiri editor session that other agents and a person may be using at the "
                    "same time. Read with kiri_read, change with kiri_replace (or kiri_edit / kiri_insert by line number), and call "
                    "kiri_save when the file on disk should change. An edit is refused, with what is there now, when the text it "
                    "replaces has changed."
                ),
            })
        if method == "ping":
            return ok({})
        if method == "tools/list":
            return ok({"tools": TOOLS})
        if method == "tools/call":
            p = msg.get("params") or {}
            name, args = p.get("name"), p.get("arguments") or {}
            fn = getattr(self, name, None) if name in {t["name"] for t in TOOLS} else None
            if fn is None:
                return {"jsonrpc": "2.0", "id": mid, "error": {"code": -32602, "message": f"unknown tool: {name}"}}
            try:
                return ok({"content": [{"type": "text", "text": fn(args)}], "isError": False})
            except ToolError as e:
                return ok({"content": [{"type": "text", "text": str(e)}], "isError": True})
            except (KeyError, ValueError, TypeError) as e:
                return ok({"content": [{"type": "text", "text": f"bad arguments for {name}: {e!r}"}], "isError": True})
        return {"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": f"method not found: {method}"}}


def main():
    ap = argparse.ArgumentParser(description="MCP bridge to a kiri editor session")
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("--socket", help="socket of a running `kiri --listen <socket>`")
    g.add_argument("--embed", metavar="KIRI", help="start a private `KIRI --embed` instead")
    opts = ap.parse_args()
    # (The socket path is used as given: Unix socket paths are limited to
    # about 100 bytes, and a relative one may be the only one short enough.)
    bridge = Bridge(opts.socket, opts.embed)
    # MCP over stdio: one JSON-RPC message per line, both ways.
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except ValueError:
            reply = {"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "parse error"}}
        else:
            reply = bridge.handle(msg)
        if reply is not None:
            sys.stdout.write(json.dumps(reply, ensure_ascii=False) + "\n")
            sys.stdout.flush()
    bridge.kiri.close()
    if bridge.watch:
        bridge.watch.close()


if __name__ == "__main__":
    main()

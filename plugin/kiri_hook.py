#!/usr/bin/env python3
"""Claude Code's hooks for kiri (#104): tell the kiri session working in this
directory what this Claude Code session is doing now.

Claude Code runs this at the events in hooks/hooks.json, with the event as
JSON on standard input. The event gives a state:

    working     UserPromptSubmit (the person sent a prompt), PostToolUse
    permission  PermissionRequest; Notification permission_prompt, elicitation_dialog
    reply       SessionStart, Stop (an answer is done); Notification idle_prompt
    ended       SessionEnd (kiri forgets the session)

and the state goes to kiri as one `agent_state` request, on a connection
made for it. kiri keeps only the state now, one per session. Events of
subagents (with `agent_id`) are not looked at: the state is the session's.

Which session: kiri matches the state with the bridge (kiri_mcp.py) by the
pid of the `claude` process both run under, since neither knows the other's
session. `KIRI_CELL` (#103), if set, goes too, and `KIRI_PLACE` (`desk` in
a panel of the hub's desk, #192, whose cells have the Ghostty grid's names),
and `KIRI_ROLE` as `role` (`lookout` for the lookout's cell). So does the
file of the conversation (`transcript_path` as `transcript`): a cell goes on
with its conversation only when that file is there (Claude Code writes none
for a session never given a prompt, and `claude --resume` of it fails).

PostToolUse comes after every tool. So the last state of each session is
kept in a small file, and a PostToolUse while it is `working` stops there,
before anything else is imported or run (see the timings in
tools/kiri_mcp_test.py).

With no kiri session for the directory, or one that cannot be reached, it
says nothing and exits 0: Claude Code without kiri goes on as before.

What SessionStart and UserPromptSubmit print goes into the conversation,
so only one thing is ever printed (#112): when a shared kiri is found, a
short note telling Claude to edit through the kiri tools (`GUIDE`). It is
printed at SessionStart (a new conversation, or one cleared or compacted),
else at the first UserPromptSubmit that finds kiri (kiri started after
Claude Code), and the session's file keeps that it was.

With 'claudelog' set in that kiri (#113), the conversation is written into
the project as Markdown, from Claude Code's own record (`transcript_path`):
when an answer is done (Stop), when a tool waits to be allowed, and at
SessionEnd; never after each tool. kiri's answer to `agent_state` says
where (null when the option is off, so nothing is written): under its
`dir`, `<when the grid was laid>/cell-<KIRI_CELL>.md` for a session in a
cell of kiri's grid, else `<date>/session-<id>.md`. A session started
again in the same cell goes on in the same file. The session's file keeps
how far the record was written (`log <offset> <section>`), so only what
is new is added; then kiri is told the file (`log`), to read it again if
it is open.

Antigravity (`agy`, #169) runs it as `kiri_hook.py --agent agy`, from the
plugin's hooks.json, with its own events and keys (`hookEventName`,
`conversationId`, camelCase), which `from_agy` reads as Claude Code's:

    working     PreInvocation (before each call of the model), PostToolUse
    reply       SessionStart, Stop (the loop ended, `fullyIdle`)

Antigravity has no event for a tool waiting to be allowed, nor for the
session's end: kiri forgets a session whose `agy` is gone. Its hooks must
write a JSON object: `{}`, or at SessionStart the note (`GUIDE`) as a step
for the model (`injectSteps`). With 'claudelog', its conversation is written
as Claude Code's is (#170), from its record of steps (`transcriptPath`,
`render_agy`), when an answer is done (Stop).

Codex CLI (#168) runs it as `kiri_hook.py --agent codex`, from its
hooks.json (`~/.codex/hooks.json` or the project's `.codex/hooks.json`,
written by the person: kiri changes no file of theirs). Its events and keys
are Claude Code's (`hook_event_name`, `session_id`, `cwd`), and so is what
it prints: plain text at SessionStart and UserPromptSubmit goes to the model
as context, the note (`GUIDE`). The states, from Codex's documentation of
2026-12-03 (not yet seen with Codex itself):

    working     UserPromptSubmit, PostToolUse
    permission  PermissionRequest
    reply       SessionStart, Stop
    ended       SessionEnd (it runs with 1 second, by default, to finish)

A subagent's hooks come with its parent's session id; those that say so
(`agent_id`, SubagentStart, SubagentStop) are not looked at. Codex's
record (`transcript_path`) is not a stable interface, its documentation
says, so its conversation is not written ('claudelog').

At SessionStart, in a repository where kiri keeps its files
(`<git dir>/kiri/`, the pull requests, #123), the checkout is put where it
belongs (#133, #145: back on the default branch when the branch's pull
request was merged, up to the upstream when it has more): `kiri_fog_pr.py
sync --log` runs in the background, as `git fetch` may take longer than
the hook's time.
"""
import json, os, subprocess, sys

PERMISSION = ("permission_prompt", "elicitation_dialog")
GUIDE = ("This session shares a kiri editor with a person (socket {}). Read and change files with the kiri tools "
         "({}), not {}: the person sees your edits as you make them, and edits are not clobbered.")
# Per agent: what the kiri tools are called, and the file tools not to use.
TOOLS = {"claude": ("mcp__plugin_kiri_kiri__*", "Read/Edit/Write"), "agy": ("the MCP server kiri_kiri", "your own file tools"),
         "codex": ("the MCP server kiri", "apply_patch or the shell")}

# The states of the events of agents other than Claude Code (#169), whose
# events `from_*` gave Claude Code's keys.
EVENTS = {
    "agy": {"PreInvocation": "working", "PostToolUse": "working", "SessionStart": "reply", "Stop": "reply"},
    "codex": {"UserPromptSubmit": "working", "PostToolUse": "working", "PermissionRequest": "permission",
              "SessionStart": "reply", "Stop": "reply", "SessionEnd": "ended"},
}
# The agents whose record of the conversation is read ('claudelog', #113, #170).
RECORDS = ("claude", "agy")
# Events that come again and again while at work: when the state is the
# same, nothing is imported or sent.
REPEATS = ("PostToolUse", "PreInvocation")


def from_agy(raw):
    """An Antigravity hook's input (#169) with Claude Code's keys."""
    paths = raw.get("workspacePaths") or []
    return {"hook_event_name": raw.get("hookEventName"), "session_id": raw.get("conversationId"),
            "cwd": raw.get("cwd") or (paths[0] if paths else None), "transcript_path": raw.get("transcriptPath"),
            "fully_idle": raw.get("fullyIdle")}


def state_of(event, agent="claude"):
    """The state an event gives, or None for one that says nothing."""
    name = event.get("hook_event_name")
    if agent != "claude":
        if event.get("agent_id"):
            return None   # a subagent's (Codex's carry the parent's session)
        # A loop that stops only to go on is still at work.
        if name == "Stop" and event.get("fully_idle") is False:
            return None
        return EVENTS.get(agent, {}).get(name)
    if event.get("agent_id") or name == "SubagentStop":
        return None
    if name in ("UserPromptSubmit", "PostToolUse"):
        return "working"
    if name == "PermissionRequest":
        return "permission"
    if name in ("SessionStart", "Stop"):
        return "reply"
    if name == "SessionEnd":
        return "ended"
    if name == "Notification":
        kind = event.get("notification_type")
        return "permission" if kind in PERMISSION else "reply" if kind == "idle_prompt" else None
    return None


def sync_later(cwd):
    """Start `kiri_fog_pr.py sync --log` in the repository at `cwd`, without
    waiting, if kiri keeps its files there (#133)."""
    try:
        p = subprocess.run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], cwd=cwd,
                           capture_output=True, text=True, timeout=1)
        if p.returncode != 0 or not os.path.isdir(os.path.join(p.stdout.strip(), "kiri")):
            return
        script = os.path.join(os.path.dirname(os.path.abspath(__file__)), "kiri_fog_pr.py")
        subprocess.Popen([sys.executable, script, "sync", "--log"], cwd=cwd, stdin=subprocess.DEVNULL,
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    except (OSError, subprocess.SubprocessError):
        pass


def last_file(session_id):
    """Where the last state of a session is kept, or None."""
    sid = "".join(c for c in str(session_id or "") if c.isalnum() or c in "-_")
    if not sid:
        return None
    state = os.environ.get("XDG_STATE_HOME") or os.path.expanduser("~/.local/state")
    return os.path.join(state, "kiri", "claude", sid)


def main(agent="claude"):
    """Tell kiri the session's state; the note to give the agent (`GUIDE`), or None."""
    try:
        event = json.loads(sys.stdin.read() or "{}")
    except ValueError:
        return None
    if not isinstance(event, dict):
        return None
    if agent == "agy":
        event = from_agy(event)
    state = state_of(event, agent)
    if state is None:
        return None
    name = event.get("hook_event_name")
    if name == "SessionStart":
        sync_later(event.get("cwd") or os.getcwd())
    # The file: the state on the first line, then `guided` once GUIDE was
    # given, and how far the log got (#113).
    last, guided, was = last_file(event.get("session_id")), False, []
    if last:
        try:
            with open(last) as f:
                was = f.read().split("\n")
            if state == "ended":
                os.remove(last)
        except OSError:
            pass
        if was and state == was[0] and name in REPEATS:
            return None   # still at work: nothing to say
        guided = "guided" in was[1:]
    logged = next((w for w in was[1:] if w.startswith("log ")), None)

    def keep():
        if last and state != "ended":
            try:
                os.makedirs(os.path.dirname(last), exist_ok=True)
                with open(last, "w") as f:
                    f.write(state + ("\nguided" if guided else "") + ("\n" + logged if logged else ""))
            except OSError:
                pass
    if name == "SessionStart":
        guided = False   # a new conversation: whatever was said is gone
    sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
    from kiri_mcp import agent_pid, connect_unix, find_session
    sock = find_session(event.get("cwd") or os.getcwd())
    guide = None
    if sock and not guided and name in ("SessionStart", "UserPromptSubmit"):
        guide = GUIDE.format(os.path.abspath(sock), *TOOLS.get(agent, TOOLS["claude"]))
        guided = True
    keep()
    pid, kind = agent_pid() if sock else (None, None)
    if not pid:
        return guide
    params = {"agent_pid": pid, "agent": kind, "session_id": event.get("session_id"), "state": state,
              "transcript": event.get("transcript_path"), "cwd": event.get("cwd"), "cell": os.environ.get("KIRI_CELL"),
              "place": os.environ.get("KIRI_PLACE"), "role": os.environ.get("KIRI_ROLE")}
    try:
        s = connect_unix(sock)
        s.settimeout(1)
        s.sendall((json.dumps({"id": 1, "method": "agent_state", "params": params}) + "\n").encode())
        answer = s.makefile("r", encoding="utf-8").readline()   # kiri has it
        log = (json.loads(answer or "{}").get("result") or {}).get("log")
        if log and agent in RECORDS and (name in ("Stop", "SessionEnd") or state == "permission"):
            path, now = write_log(event, log, logged, agent)
            if now != logged:
                logged = now
                keep()
            if path:
                params["log"] = path
                s.sendall((json.dumps({"id": 2, "method": "agent_state", "params": params}) + "\n").encode())
                s.makefile("r", encoding="utf-8").readline()
        s.close()
    except (OSError, ValueError, AttributeError):
        pass
    return guide


def safe(s):
    """`s` as a piece of a file name."""
    return "".join(c for c in str(s or "") if c.isalnum() or c in "-_.").lstrip(".") or "x"


def log_path(event, log):
    """The file of this session's conversation under kiri's `log` answer."""
    import time
    cell = os.environ.get("KIRI_CELL")
    if cell and log.get("grid"):
        return os.path.join(log["dir"], time.strftime("%Y-%m-%d-%H%M", time.localtime(log["grid"])), f"cell-{safe(cell)}.md")
    return os.path.join(log["dir"], time.strftime("%Y-%m-%d"), f"session-{safe(event.get('session_id'))[:8]}.md")


def clock(entry, form="%H:%M"):
    """The local time of a record's entry."""
    import datetime
    try:
        t = datetime.datetime.fromisoformat(str(entry.get("timestamp") or entry.get("created_at")).replace("Z", "+00:00"))
    except ValueError:
        t = datetime.datetime.now()
    return t.astimezone().strftime(form)


def one_line(value, width=200):
    """A tool's input on one line, cut at `width`."""
    s = json.dumps(value, ensure_ascii=False)
    return s if len(s) <= width else s[:width - 1] + "…"


def render(entries, section, first):
    """Markdown for the record's `entries`, after a log that ended in
    `section` ("", "person", "claude" or "tool"); `first`: the session's
    start, with a heading. Returns the text and the section it ends in.
    The person's words and Claude's go as they are, a tool call as its
    name and input on one line; tool results, thinking, subagents' and
    Claude Code's own entries are left out."""
    import re
    out = []
    talk = [e for e in entries if e.get("type") in ("user", "assistant") and isinstance(e.get("message"), dict)
            and not any(e.get(k) for k in ("isSidechain", "isMeta", "isCompactSummary", "isVisibleInTranscriptOnly"))]
    if first and talk:
        model = next((e["message"].get("model") for e in talk if e["type"] == "assistant" and e["message"].get("model")), None)
        out.append(f"# Claude Code {clock(talk[0], '%Y-%m-%d %H:%M')}\n\n- session: `{first}`\n" + (f"- model: `{model}`\n" if model else ""))
        section = ""
    for e in talk:
        msg = e["message"]
        content = msg.get("content")
        parts = [{"type": "text", "text": content}] if isinstance(content, str) else content if isinstance(content, list) else []
        if e.get("type") == "user":
            texts = (str(p.get("text") or "") for p in parts if isinstance(p, dict) and p.get("type") == "text")
            texts = (re.sub(r"(?s)<(task-notification|system-reminder)>.*?</\1>", "", t).strip() for t in texts)
            said = "\n\n".join(t for t in texts if t)
            if said:   # else tool results
                out.append(f"\n## 人 ({clock(e)})\n\n{said}\n")
                section = "person"
        elif e.get("type") == "assistant":
            for p in parts:
                if not isinstance(p, dict):
                    continue
                text = str(p.get("text") or "").strip() if p.get("type") == "text" else None
                tool = p.get("type") == "tool_use"
                if not text and not tool:
                    continue
                if section not in ("claude", "tool"):
                    out.append(f"\n## Claude ({clock(e)})\n")
                if tool:
                    out.append(("" if section == "tool" else "\n") + f"- `{p.get('name')}` {one_line(p.get('input'))}\n")
                    section = "tool"
                else:
                    out.append(f"\n{text}\n")
                    section = "claude"
    return "".join(out), section


def agy_call(call):
    """An Antigravity tool call: its name and input (each argument is a
    JSON text); an MCP tool by its own name (`kiri_read`)."""
    def value(v):
        if isinstance(v, str):
            try:
                return json.loads(v)
            except ValueError:
                return v
        return v
    args = {k: value(v) for k, v in (call.get("args") or {}).items()} if isinstance(call.get("args"), dict) else {}
    if call.get("name") == "call_mcp_tool" and args.get("ToolName"):
        return args["ToolName"], value(args.get("Arguments")) or {}
    return call.get("name"), args


def render_agy(entries, section, first):
    """Markdown for Antigravity's record of steps (#170), as `render` for
    Claude Code's: the person's request (`USER_INPUT`, inside
    `<USER_REQUEST>`), the model's words and tool calls (`PLANNER_RESPONSE`);
    tool results (`GENERIC`), thinking and system messages are left out."""
    import re
    out = []
    steps = [e for e in entries if e.get("type") in ("USER_INPUT", "PLANNER_RESPONSE")]
    if first and steps:
        model = next((e.get("model") for e in steps if e.get("model")), None)
        out.append(f"# Antigravity {clock(steps[0], '%Y-%m-%d %H:%M')}\n\n- session: `{first}`\n" + (f"- model: `{model}`\n" if model else ""))
        section = ""
    for e in steps:
        if e["type"] == "USER_INPUT":
            text = str(e.get("content") or "")
            m = re.search(r"(?s)<USER_REQUEST>(.*?)</USER_REQUEST>", text)
            said = (m.group(1) if m else re.sub(r"(?s)<([A-Z_]+)>.*?</\1>", "", text)).strip()
            if said:
                out.append(f"\n## 人 ({clock(e)})\n\n{said}\n")
                section = "person"
            continue
        text = str(e.get("content") or "").strip()
        calls = [c for c in e.get("tool_calls") or [] if isinstance(c, dict)]
        if (text or calls) and section not in ("claude", "tool"):
            out.append(f"\n## Antigravity ({clock(e)})\n")
        if text:
            out.append(f"\n{text}\n")
            section = "claude"
        for c in calls:
            name, args = agy_call(c)
            out.append(("" if section == "tool" else "\n") + f"- `{name}` {one_line(args)}\n")
            section = "tool"
    return "".join(out), section


def write_log(event, log, logged, agent="claude"):
    """Add what is new in the session's record to its log. Returns the
    log's path (None when nothing was added) and the new `log ...` line of
    the session's file."""
    record = event.get("transcript_path")
    if not record or not isinstance(log, dict) or not log.get("dir"):
        return None, logged
    try:
        offset, section = (logged or "log 0 ").split(" ", 2)[1:]
        offset = int(offset)
    except ValueError:
        offset, section = 0, ""
    with open(record, "rb") as f:
        if offset > os.fstat(f.fileno()).st_size:
            offset, section = 0, ""   # not the record it was
        f.seek(offset)
        data = f.read()
    data = data[:data.rfind(b"\n") + 1]   # whole lines: the last may be half written
    entries = []
    for line in data.splitlines():
        try:
            e = json.loads(line)
        except ValueError:
            continue
        if isinstance(e, dict):
            entries.append(e)
    text, section = (render_agy if agent == "agy" else render)(entries, section, offset == 0 and (event.get("session_id") or "?"))
    line = f"log {offset + len(data)} {section}"
    path = log_path(event, log)
    if not text:
        return None, line
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "a", encoding="utf-8") as f:
        if f.tell() == 0:
            text = text.lstrip("\n")
        elif text.startswith("#"):
            text = "\n" + text   # a session started again in the cell
        f.write(text)
    return path, line


if __name__ == "__main__":
    who = sys.argv[sys.argv.index("--agent") + 1] if "--agent" in sys.argv[:-1] else "claude"
    note = None
    try:
        note = main(who)
    except Exception:   # never in the agent's way
        pass
    if who in ("claude", "codex"):
        # What SessionStart and UserPromptSubmit print goes into the conversation.
        if note:
            print(note)
    else:
        # Antigravity reads a JSON object; a step it gives the model.
        print(json.dumps({"injectSteps": [{"systemMessage": {"systemMessage": note}}]} if note else {}))
    sys.exit(0)

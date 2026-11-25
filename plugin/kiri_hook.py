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
session. `KIRI_CELL` (#103), if set, goes too.

PostToolUse comes after every tool. So the last state of each session is
kept in a small file, and a PostToolUse while it is `working` stops there,
before anything else is imported or run (see the timings in
tools/kiri_mcp_test.py).

With no kiri session for the directory, or one that cannot be reached, it
says nothing and exits 0: Claude Code without kiri goes on as before.
Nothing is ever written to standard output (Claude Code would add what
SessionStart and UserPromptSubmit print to the conversation).
"""
import json, os, sys

PERMISSION = ("permission_prompt", "elicitation_dialog")


def state_of(event):
    """The state an event gives, or None for one that says nothing."""
    name = event.get("hook_event_name")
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


def last_file(session_id):
    """Where the last state of a session is kept, or None."""
    sid = "".join(c for c in str(session_id or "") if c.isalnum() or c in "-_")
    if not sid:
        return None
    state = os.environ.get("XDG_STATE_HOME") or os.path.expanduser("~/.local/state")
    return os.path.join(state, "kiri", "claude", sid)


def main():
    try:
        event = json.loads(sys.stdin.read() or "{}")
    except ValueError:
        return
    if not isinstance(event, dict):
        return
    state = state_of(event)
    if state is None:
        return
    last = last_file(event.get("session_id"))
    if last:
        try:
            if state == "ended":
                os.remove(last)
            else:
                with open(last) as f:
                    was = f.read()
                if state == was and event.get("hook_event_name") == "PostToolUse":
                    return   # still at work: nothing to say
        except OSError:
            pass
        if state != "ended":
            try:
                os.makedirs(os.path.dirname(last), exist_ok=True)
                with open(last, "w") as f:
                    f.write(state)
            except OSError:
                pass
    sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
    from kiri_mcp import claude_pid, connect_unix, find_session
    sock = find_session(event.get("cwd") or os.getcwd())
    pid = sock and claude_pid()
    if not pid:
        return
    params = {"claude_pid": pid, "session_id": event.get("session_id"), "state": state,
              "cwd": event.get("cwd"), "cell": os.environ.get("KIRI_CELL")}
    try:
        s = connect_unix(sock)
        s.settimeout(1)
        s.sendall((json.dumps({"id": 1, "method": "agent_state", "params": params}) + "\n").encode())
        s.makefile("r", encoding="utf-8").readline()   # the answer: kiri has it
        s.close()
    except OSError:
        pass


if __name__ == "__main__":
    try:
        main()
    except Exception:   # never in Claude Code's way
        pass
    sys.exit(0)

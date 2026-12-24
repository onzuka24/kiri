#!/usr/bin/env python3
"""MCP bridge: lets an AI agent (Claude Code and others) edit through kiri.

kiri speaks its own JSON-lines RPC; agents call tools over MCP (Model Context
Protocol). This program sits between them: an MCP server on stdin/stdout that
turns each tool call into RPC calls. Only the standard library is used.

Three ways to reach an editor:

    python3 plugin/kiri_mcp.py
        Find one (the Claude Code plugin, #80): at the first tool call, the
        `kiri --listen` session working in this directory (or one above it)
        if there is one, else a private `kiri --embed` (`kiri` on PATH, or
        `--kiri`). Starting the bridge alone starts nothing.

    python3 plugin/kiri_mcp.py --socket /tmp/k.sock
        Join a session someone is looking at (`kiri --listen /tmp/k.sock`).
        Several agents can connect to the same session; the person at the
        screen sees their edits arrive and can type too.

    python3 plugin/kiri_mcp.py --embed target/release/kiri
        Start a private `kiri --embed` with no screen (one agent on its own).

Register it with Claude Code:

    claude mcp add kiri -- python3 /path/to/plugin/kiri_mcp.py --socket /tmp/k.sock

or install the plugin (`plugin/`, see the README), which does that for you.

`--tools kiri_read,kiri_replace,...` offers only the tools named: for small
models, which pick better from fewer, and for agents that must not have some
(those working in a deep fog get neither kiri_fog nor kiri_commit).

`--fog peer` is for Claude Code sessions started separately that work on one
kiri as equals, with no one to run the others (#88): kiri_fog offers only
`join`, `leave` and `status`. Each session joins when it starts (the first
brings the fog) and leaves when it is done; the last to leave gets the diff
of everything and checks and commits it.

`--role lookout` (or `KIRI_ROLE=lookout` in the environment, for the plugin's
bridge: `KIRI_ROLE=lookout claude --agent kiri:kiri-lookout`) makes the bridge a
lookout (#102): it says `hello` with the role `lookout`, so that kiri refuses
all it could change, it offers only the tools that read, and kiri_report,
which puts what the lookout finds on its list (`kiri --status`, kiri view,
and kiri_lookouts for the agents). A lookout needs a shared session: it does
not start a kiri of its own.

The tools (lines are numbered from 1, as editors show them):

    kiri_list_buffers   the files open in the session, with their versions
    kiri_read           read a file, or some of its lines, with line numbers
    kiri_replace        replace pieces of text that each occur once in the file
    kiri_substitute     replace every match of a regular expression
    kiri_edit           replace a range of lines, saying what they held
    kiri_insert         insert lines before a line
    kiri_write          write a whole file (one only you are editing, or a new one)
    kiri_search         find a regular expression in a file
    kiri_save           write a file to disk
    kiri_commit         commit to git the changes this agent made, and only those
    kiri_fog            deep fog: enter it, see what changed, clear it (for whoever runs the agents);
                        join it and leave it (for sessions working as equals)
    kiri_agents         the agents connected to the session now, and the file each was last at
    kiri_wait_changes   wait until someone changes a file (--socket only)
    kiri_help           kiri's help: a key, an Ex command, an option, deep fog, these tools
    kiri_lookouts       what the lookouts of the session find now (all of it, or about one file)
    kiri_report         (a lookout's only) the problems the lookout finds now, replacing the ones before

In a shared session the bridge says who it is (`hello`, the name from
`--name`, else `agent-<pid>`), so that the person at the screen and the
agent that runs the others can see who is there now (kiri_agents). It also
says the pid of the `claude` it runs under, which ties it to the state the
plugin's hooks send (kiri_hook.py, #104).

Edits never clobber someone else's work: `kiri_replace` and `kiri_edit` go in
only if the text they replace is still what the caller read. If it is not,
the answer says what is there now, and the caller decides again.

What takes an agent's time is the number of calls and how much it has to
write in each, not the editor. So one call can carry many changes
(`kiri_replace` with `edits`, `kiri_substitute`), and every editing tool can
save in the same call (`save`). Regular expressions are Python's (`re`).

Each agent has its own bridge, and the bridge remembers the changes that went
in through it (as hunks with a few lines of context). `kiri_commit` applies
those to the file as it is in HEAD and commits the result: several agents can
work in one file and still leave one commit each. kiri itself keeps no record
of who changed what. A change made on top of someone else's uncommitted change
cannot be committed alone: the commit is refused until theirs is in.
"""
import argparse, base64, contextlib, difflib, glob, json, os, queue, re, shutil, socket, subprocess, sys, tempfile, threading, time, urllib.parse

PROTOCOL = "2025-06-18"
# The id of the bridge's own request to the client (`roots/list`, #167).
ROOTS_ID = "kiri-roots"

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
            "Replace pieces of text in a file, in the shared kiri editor session. Give one `old_text` / `new_text`, or several in "
            "`edits` to make many changes with one call (do that when a file needs more than one: each call takes time). Every "
            "`old_text` must be copied exactly from the file (whitespace included) and must occur exactly once: add surrounding lines if "
            "it does not. Either all the changes go in or none does. A change goes in only if its text is still there, so it cannot "
            "overwrite what another agent changed in the meantime; if it is gone, read the file again and decide again. Set `save` to "
            "write the file to disk in the same call."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file."},
                "old_text": {"type": "string", "description": "The text to replace, exactly as it is in the file. Must occur once."},
                "new_text": {"type": "string", "description": "The text to put in its place (empty to delete)."},
                "edits": {
                    "type": "array",
                    "description": "Several replacements at once, instead of old_text / new_text.",
                    "items": {
                        "type": "object",
                        "properties": {"old_text": {"type": "string"}, "new_text": {"type": "string"}},
                        "required": ["old_text", "new_text"],
                        "additionalProperties": False,
                    },
                },
                "save": {"type": "boolean", "description": "Also write the file to disk after the change. Default: false."},
            },
            "required": ["path"],
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_substitute",
        "description": (
            "Replace every match of a regular expression in a file of the shared kiri editor session, with one call: the fast way to "
            "rename something or to make the same change in many places. `pattern` is a Python regular expression (`^` and `$` match "
            "at line ends; use `(?s)` to let `.` cross lines) and `replacement` a Python replacement template (`\\1`, `\\g<name>`). Pass "
            "in `count` how many replacements you expect: if the number of matches differs, nothing is changed and the answer lists the "
            "matching lines. Set `save` to write the file to disk in the same call."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file."},
                "pattern": {"type": "string", "description": "Python regular expression."},
                "replacement": {"type": "string", "description": "Replacement template (\\1 and \\g<name> refer to groups)."},
                "count": {"type": "integer", "description": "The number of replacements you expect. Nothing is changed if it differs."},
                "save": {"type": "boolean", "description": "Also write the file to disk after the change. Default: false."},
            },
            "required": ["path", "pattern", "replacement"],
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_edit",
        "description": (
            "Replace lines start_line..end_line (inclusive, from 1) of a file in the shared kiri editor session. Pass in `expect` the "
            "text of those lines exactly as kiri_read gave it (without the line numbers). The edit goes in only if the lines still hold "
            "that text. If they do not, because another agent changed them or lines moved, the answer shows what the lines hold now: "
            "use it to decide again, there is no need to read first. Prefer kiri_replace or kiri_substitute for several changes."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file."},
                "start_line": {"type": "integer", "description": "First line to replace (from 1)."},
                "end_line": {"type": "integer", "description": "Last line to replace, inclusive."},
                "new_text": {"type": "string", "description": "The lines to put there, separated by newlines. Empty to delete the lines."},
                "expect": {"type": "string", "description": "What those lines hold now, as read. Lines separated by newlines."},
                "save": {"type": "boolean", "description": "Also write the file to disk after the change. Default: false."},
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
                "save": {"type": "boolean", "description": "Also write the file to disk after the change. Default: false."},
            },
            "required": ["path", "line", "text"],
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_search",
        "description": "Find a Python regular expression in a file of the shared kiri editor session. Returns the matching lines with their numbers.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file."},
                "pattern": {"type": "string", "description": "Python regular expression (`^` and `$` match at line ends)."},
                "limit": {"type": "integer", "description": "At most this many matching lines. Default: 100."},
            },
            "required": ["path", "pattern"],
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_write",
        "description": (
            "Write the whole content of a file in the shared kiri editor session: for a new file, or to rewrite a file that only you "
            "are editing. Read the whole file with kiri_read first and pass in `version` the version it showed, or the version the "
            "answer of your own last edit of the file showed (neither is needed for a new or empty file). The write is refused if "
            "the file is at another version now, so it never wipes out someone else's work: then read it again, or change "
            "only your part with kiri_replace. Lines you leave as they were do not count as your changes for kiri_commit. For a few "
            "changes in a large file, kiri_replace or kiri_substitute is faster (you write less)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file."},
                "content": {"type": "string", "description": "The whole new content of the file."},
                "version": {"type": "integer", "description": "The version of the file your content is based on: as kiri_read showed it "
                            "when you read the whole file, or as the answer of your own last edit of it showed it."},
                "save": {"type": "boolean", "description": "Also write the file to disk after the change. Default: false."},
            },
            "required": ["path", "content"],
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_save",
        "description": "Write a file of the shared kiri editor session to disk. Until then edits are only in the editor (tests and other programs read the disk).",
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file."},
                "force": {"type": "boolean", "description": (
                    "Write even though the file changed on disk since kiri read it (something outside kiri wrote it), "
                    "replacing what is on disk with the editor's text. Only when the person says so. Default: false.")},
            },
            "required": ["path"],
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_commit",
        "description": (
            "Commit to git the changes YOU made with these tools since your last commit, and only those: changes that other agents or "
            "the user made to the same files stay uncommitted, for them to commit. Also writes the files to disk. If one of your "
            "changes was made on top of someone else's change that is not committed yet (you edited a line they had added or changed), "
            "nothing is committed and the answer says where: call again with `wait_seconds` to wait for their commit (if the answer then says "
            "that waiting may not help, do what it says). Do not use `git` yourself for "
            "this: `git commit` would take everyone's changes, and a commit you build by hand from the working tree cannot tell yours "
            "from theirs. To delete whole files, give them in `remove`: they go from git and from the disk in the same commit. On an editor shared "
            "with others, in a repository with a remote, the commits go on the branch checked out (on the default branch, a new branch "
            "is made there and checked out first; the files stay as they are), HEAD and the index move with them, and the branch is "
            "pushed, with one draft pull request that each commit adds its part to. The repository's `.kiri/git.json` may name the "
            "branch, or turn the push and the pull request off (`push: false`: the commits stay on the checkout). On an editor of "
            "your own (--embed), or in a repository with no remote: on the local HEAD."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "message": {"type": "string", "description": "The commit message."},
                "body": {"type": "string", "description": "On a shared editor: your part of the pull request's description (what the diff does not say; `Closes #N` for an issue it settles). Default: the message's body."},
                "paths": {"type": "array", "items": {"type": "string"}, "description": "Commit only your changes to these files. Default: all files you changed."},
                "wait_seconds": {"type": "number", "description": "If your changes sit on someone else's uncommitted change, wait up to this long for their commit instead of refusing at once. Default: 0."},
                "remove": {"type": "array", "items": {"type": "string"}, "description": "Files to delete in this commit, from git and from the disk (the only way to delete a file with these tools). Each must be as HEAD has it, on disk and in the editor: a file someone has changed is not removed, and nothing is committed."},
            },
            "required": ["message"],
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_agents",
        "description": (
            "Who is working in this session now, for whoever runs a team of agents: each connected agent's name, how long it "
            "has been quiet, and the file it was last at; for a Claude Code session with the kiri plugin, also whether it is at work "
            "or waiting for the person (to allow a tool, or for the next prompt). An agent that disconnected is gone from the list (it is done)."
        ),
        "inputSchema": {"type": "object", "properties": {}, "additionalProperties": False},
    },
    {
        "name": "kiri_fog",
        "description": (
            "Deep fog, for whoever runs a team of agents on this session (not for the agents themselves). `enter`: from now on the "
            "agents' edits go in without anyone minding the order or each other's half-done work, and nobody commits on their own "
            "(kiri_commit is refused). `status`: which files changed since, with lines added and removed (with `path`, that file's "
            "diff). `clear`: the fog clears and the answer is the diff of everything since `enter`, to check (run the tests) and "
            "commit in one go; refused while another Claude Code session on this editor is at work, unless `force`. `join` / "
            "`leave` are for sessions working as equals with nobody to run them: the first `join` brings the fog, and the last "
            "`leave` clears it and gets the diff."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["enter", "status", "clear", "join", "leave"], "description": "Default: status."},
                "path": {"type": "string", "description": "With status: the diff of this file."},
                "force": {"type": "boolean", "description": "With clear: clear although others are at work (their half-done changes go in)."},
            },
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
    {
        "name": "kiri_help",
        "description": (
            "Read kiri's help (Markdown): what a key, an Ex command or an option does, and kiri's own features (deep fog and how to "
            "run agents in it, these tools, the RPC). Name the topic as typed: `gc`, `<C-w>s`, `i_<C-r>` (Insert mode), `:s` (Ex "
            "command), `'deepfog'` (option), `kiri_fog`, or a word (`fog`). Several matches give a list of names to ask for. No "
            "topic gives the contents."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "topic": {"type": "string", "description": "What to look up. Default: the contents."},
                "lang": {"type": "string", "enum": ["en", "ja"], "description": "The language. Default: en."},
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_sketch",
        "description": (
            "The person's drawings by hand, as pictures (#261): what they drew with `:Draw` (or `kiri-hub draw`) is saved in "
            "`.kiri/sketch/` of kiri's working directory. Gives the latest, or the one named, and the list of the others. Look "
            "when the person says they drew something (a layout, a diagram, what a screen should look like) or points you at a "
            "sketch: it is part of their instructions."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "name": {"type": "string", "description": "A sketch by its file name, as the list gives it. Default: the latest."},
                "count": {"type": "integer", "description": "How many of the latest to show (1 to 4). Default: 1."},
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_lookouts",
        "description": (
            "What the lookouts of this session find now: programs and read-only Claude Code sessions that watch the edits, "
            "unsaved ones included, and tell what is broken or stale (a build error, a caller, test or doc still saying the old "
            "thing) without changing anything. Each lookout's list is what it finds now, not a history. Look before you say you "
            "are done or commit; with `path`, only what they say about that file. Others' half-done work can show up too (in a "
            "deep fog, that is normal): fix what is about your own changes."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {"path": {"type": "string", "description": "Only the problems in this file. Default: all."}},
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_diagnostics",
        "description": (
            "The problems the language servers (rust-analyzer and others) find now in the files as they are in the editor, "
            "unsaved changes included: errors, warnings and hints, each at file:line:column (from 1). With `path`, that file "
            "(its server starts if it was not running); without, every file a server told of, open or not. Waits up to "
            "`wait_seconds` for the servers to finish with the latest text (reading the project at first; rust-analyzer runs "
            "`cargo check` after a save). Faster than a build to see whether an edit broke something. Needs kiri built with "
            "its lsp feature and the language servers on (`'lsp'`)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Only this file. Default: every file."},
                "wait_seconds": {"type": "number", "description": "Wait at most this long for the servers. Default: 20."},
            },
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_lsp",
        "description": (
            "Ask the language server about a name in a file: where it is defined (`definition`), where its type is defined "
            "(`type_definition`), its implementations (`implementation`), every place that uses it (`references`), or its "
            "type and documentation (`hover`, Markdown). Give "
            "the line (from 1) and the name as written on that line (`symbol`; `occurrence` for its 2nd, 3rd ... on the "
            "line). Answers file:line:column (from 1) with each line's text. It reads the editor's text, unsaved changes "
            "included, and knows the language: more exact than a text search for callers or a definition. Needs kiri built "
            "with its lsp feature and the language servers on (`'lsp'`)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file."},
                "line": {"type": "integer", "description": "The line the name is on, from 1."},
                "symbol": {"type": "string", "description": "The name, as written on that line."},
                "occurrence": {"type": "integer", "description": "Which of the name's places on the line, from 1. Default: 1."},
                "what": {"type": "string", "enum": ["definition", "type_definition", "implementation", "references", "hover"], "description": "Default: definition."},
                "wait_seconds": {"type": "number", "description": "Wait at most this long for the answer. Default: 20."},
            },
            "required": ["path", "line", "symbol"],
            "additionalProperties": False,
        },
    },
    {
        "name": "kiri_report",
        "description": (
            "Tell the person what you, a lookout, find now: the list replaces the one you reported before, so give all the "
            "problems each time, and an empty list once nothing is wrong. The person sees it in kiri --status and kiri view; "
            "it goes when you do. Each problem: the file (`path`), the line (from 1), `severity` (error: wrong or broken; "
            "warning: stale or misleading; info: worth a look) and `text`, one sentence."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "items": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "path": {"type": "string"},
                            "line": {"type": "integer"},
                            "col": {"type": "integer"},
                            "severity": {"type": "string", "enum": ["error", "warning", "info"]},
                            "text": {"type": "string"},
                        },
                        "required": ["text"],
                        "additionalProperties": False,
                    },
                },
            },
            "required": ["items"],
            "additionalProperties": False,
        },
    },
]

# The tools a lookout has (`--role lookout`, #102): those that read, and its report.
# The role in `agents`: `ghost` from a kiri of before #188.
LOOKOUT_ROLES = ("lookout", "ghost")
# The pictures kiri_sketch sends (#261), and the most it sends of one: an
# image larger than this is named for the agent to read itself.
SKETCH_TYPES = {".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".gif": "image/gif", ".webp": "image/webp"}
SKETCH_MAX = 5_000_000

LOOKOUT_TOOLS = {"kiri_list_buffers", "kiri_read", "kiri_search", "kiri_agents", "kiri_wait_changes", "kiri_help", "kiri_lookouts", "kiri_report", "kiri_diagnostics", "kiri_lsp"}

# The fog's branch and pull request (#123).
FOG_PR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "kiri_fog_pr.py")
# The tools that change files: the first of them in a deep fog says so (#123).
FOG_EDITS = {"kiri_replace", "kiri_substitute", "kiri_edit", "kiri_insert", "kiri_write", "kiri_save"}

# kiri_fog for sessions working as equals (`--fog peer`, #88).
PEER_FOG = {
    "name": "kiri_fog",
    "description": (
        "Deep fog shared by the sessions working on this editor as equals. `join` when you start: the first one to join brings "
        "the fog, and from then on everyone's edits go in without minding the order or each other's half-done work; nobody "
        "commits on their own (kiri_commit is refused). `status`: which files changed since the fog came (with `path`, that "
        "file's diff). `leave` when your part is done: if others are still in, that is all. If you are the last, the fog clears "
        "and the answer is the diff of everything: then check it (save the files, build, run the tests, fix what fails) and "
        "commit only those files, once, for the whole change."
    ),
    "inputSchema": {
        "type": "object",
        "properties": {
            "action": {"type": "string", "enum": ["join", "status", "leave"], "description": "Default: status."},
            "path": {"type": "string", "description": "With status: the diff of this file."},
        },
        "additionalProperties": False,
    },
}


# What a Claude Code session is doing, as its hooks told kiri (#104).
CLAUDE_STATES = {
    "working": "at work",
    "permission": "waiting for the person to allow a tool",
    "reply": "waiting for the person's next prompt",
}


# The end of kiri_commit's refusals (#232): a change on disk by a program
# (a formatter run in the shell, read back by kiri) is someone else's too,
# and a refusal is never a reason to commit with git.
BY_A_PROGRAM = ("\nIf that text was written by a program you ran in the shell (a formatter, a generator), kiri read it back as "
                "someone else's: next time, put the program's result in with kiri_write instead of letting it write the disk. Either "
                "way, do not commit with `git commit` or a commit built by hand: tell the person why kiri_commit refused, and decide "
                "with them.")


class ToolError(Exception):
    """A failure the agent should read and act on (not a broken bridge)."""


def find_session(cwd):
    """The socket of the `kiri --listen` session for directory `cwd`.
    `KIRI_SOCKET`, when a kiri answers there, comes first: a kiri passes it
    to what it starts (#108), which then needs no search. (A kiri that died
    leaves its socket's file: then it is not used, as by `server::find_session`.)
    Else, of the sessions working in `cwd` or in a directory above it, the
    closest (then the newest). Each session leaves
    `<state>/kiri/sessions/<pid>.json`; the files of sessions whose process
    is gone are removed here."""
    given = os.environ.get("KIRI_SOCKET")
    if given:
        try:
            connect_unix(given).close()
            return given
        except OSError:
            pass
    state = os.environ.get("XDG_STATE_HOME") or os.path.expanduser("~/.local/state")
    here = os.path.realpath(cwd)
    best = None
    for f in glob.glob(os.path.join(state, "kiri", "sessions", "*.json")):
        try:
            info = json.load(open(f))
            os.kill(int(info["pid"]), 0)
        except ProcessLookupError:
            try:
                os.remove(f)
            except OSError:
                pass
            continue
        except PermissionError:
            pass  # alive, someone else's
        except (OSError, ValueError, KeyError, TypeError):
            continue
        top = os.path.realpath(info.get("cwd", ""))
        if (here == top or here.startswith(top.rstrip(os.sep) + os.sep)) and os.path.exists(info.get("socket", "")):
            key = (len(top), info.get("started", 0))
            if best is None or key > best[0]:
                best = (key, info["socket"])
    return best and best[1]


def connect_unix(path):
    """A Unix socket connected to `path`, which may be longer than the ~100
    bytes such paths are limited to: then it is reached from its directory."""
    s = socket.socket(socket.AF_UNIX)
    if len(os.fsencode(path)) < 100:
        s.connect(path)
        return s
    here = os.getcwd()
    try:
        os.chdir(os.path.dirname(path) or ".")
        s.connect(os.path.basename(path))
    finally:
        os.chdir(here)
    return s


# The AI agents whose kiri tools and hooks kiri ties together (#167), by
# the name of their program, and how to call them to a person.
AGENTS = {"claude": "Claude Code", "agy": "Antigravity", "codex": "Codex"}


def agent_kind(args, also=None):
    """The kind of agent a command line (as `ps` shows it) runs, or None:
    a program of `AGENTS` (or `also`) by its name, as itself or as a script
    run by node (or a shell), or Claude Code's script."""
    argv = args.split()
    for a in argv[:2]:
        n = os.path.basename(a)
        if n in AGENTS or (also and n == also):
            return n
    return "claude" if len(argv) > 1 and argv[1].endswith("claude-code/cli.js") else None


def agent_pid():
    """The pid and kind of the AI agent this process runs under, or (None,
    None). The agent starts both the bridge and its hooks (kiri_hook.py),
    and neither is told the other's session: the pid of their agent ties
    them (#104). `KIRI_AGENT` (set by kiri's grid and `:Agent`, #166) is
    one more name to look for. One `ps` for all processes, then up the
    parents."""
    try:
        out = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,args="], capture_output=True, text=True, timeout=2).stdout
    except (OSError, subprocess.SubprocessError):
        return None, None
    procs = {}
    for line in out.splitlines():
        f = line.split(None, 2)
        if len(f) >= 2 and f[0].isdigit() and f[1].isdigit():
            procs[int(f[0])] = (int(f[1]), f[2] if len(f) > 2 else "")
    also = os.environ.get("KIRI_AGENT") or None
    pid, seen = os.getppid(), set()
    while pid in procs and pid > 1 and pid not in seen:
        seen.add(pid)
        kind = agent_kind(procs[pid][1], also)
        if kind:
            return pid, kind
        pid = procs[pid][0]
    return None, None


def agent_label(row):
    """A session of `agents` whose bridge has not connected, for a person:
    `(Claude Code 2)`, by its cell or its process."""
    kind = row.get("agent") or "claude"
    return f"({AGENTS.get(kind, kind)} {row.get('cell') or row.get('agent_pid')})"


# The directory the agent works in, as its client says with MCP's roots
# (#167): Antigravity starts a plugin's MCP server in the plugin's own
# directory, not the project's. None: the bridge's working directory.
ROOT = None


def here():
    """The directory the agent works in: the client's root, else ours."""
    return ROOT or os.getcwd()


class Kiri:
    """A connection to kiri's JSON-lines RPC: a `--listen` socket, or the
    stdio of a `kiri --embed` started here. With neither, the first call
    looks for a session (`find_session`), else starts a private kiri
    (`kiri_bin`, or `kiri` on PATH)."""

    def __init__(self, sock_path=None, embed=None, name=None, role="agent", kiri_bin=None):
        self.sock_path, self.embed = sock_path, embed
        self.name, self.role = name, role
        self.kiri_bin = kiri_bin
        self.r = self.w = self.proc = self.sock = None
        # The lines read by the connection's reading thread (`_read`).
        self.q = None
        self.n = 0
        # Set when no shared session was found and a private kiri was
        # started instead (#112): the bridge tells the agent once.
        self.private = None
        # What kiri found of files changed on disk outside it while it
        # answered (#234: `git switch`, a pull, a formatter), for the
        # answer of the tool that called.
        self.outside = []

    def decide(self):
        """With no --socket or --embed: which editor to use, decided once."""
        if self.sock_path or self.embed:
            return
        self.sock_path = find_session(here())
        if not self.sock_path and self.role == "lookout":
            raise ToolError("a lookout looks at a shared kiri, and there is no `kiri --listen` session for this directory "
                            "(start one, or :Listen in the kiri you use)")
        if not self.sock_path:
            self.private = here()
            self.embed = self.kiri_bin or shutil.which("kiri")
            if not self.embed:
                raise ToolError("kiri is not installed: no `kiri` on PATH, and no `kiri --listen` session for this directory. "
                                "Build it and put it on PATH (`cargo install --path .` in the kiri repository), or start the bridge with --kiri.")

    def connect(self):
        if self.r:
            return
        self.decide()
        if self.embed:
            # In the agent's directory: relative paths are the project's.
            self.proc = subprocess.Popen([self.embed, "--embed"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8",
                                         cwd=here())
            self.r, self.w = self.proc.stdout, self.proc.stdin
        else:
            try:
                s = connect_unix(self.sock_path)
            except OSError as e:
                raise ToolError(f"cannot reach kiri at {self.sock_path}: {e}. Is `kiri --listen {self.sock_path}` running?")
            self.sock = s
            self.r = s.makefile("r", encoding="utf-8")
            self.w = s.makefile("w", encoding="utf-8")
        # One thread reads every line, and waiting with a timeout is a wait
        # on the queue. A timeout on the socket itself breaks it: the file
        # of `makefile` reads nothing more after one (`cannot read from timed
        # out object`), which took the bridge down after a kiri_wait_changes
        # that saw nothing (as #71 found for the browser's window).
        self.q = queue.Queue()
        threading.Thread(target=self._read, args=(self.r, self.q), daemon=True).start()
        if not self.embed:
            # Say who this is (a kiri from before #81 does not know `hello`),
            # and which agent runs it: its hooks say its state (#104, #167).
            who = {"name": self.name or f"{self.role}-{os.getpid()}", "role": self.role}
            if self.role in ("agent", "lookout"):
                pid, kind = agent_pid()
                who.update(agent_pid=pid, agent=kind, cell=os.environ.get("KIRI_CELL"), place=os.environ.get("KIRI_PLACE"))
            try:
                self.call("hello", **who)
            except ToolError:
                # A kiri from before #188 calls the lookout a ghost.
                if self.role == "lookout":
                    try:
                        self.call("hello", **dict(who, role="ghost"))
                    except ToolError:
                        pass

    @staticmethod
    def _read(r, q):
        """The reading thread of one connection: its lines, then "" at the
        end (kiri gone, or the connection closed here)."""
        try:
            for line in r:
                q.put(line)
        except (OSError, ValueError):
            pass
        q.put("")

    def close(self):
        # The reading thread ends at the end of what it reads: the socket
        # shut down, or kiri's process gone. Its file is left to it (closing
        # it here could wait for the read it is in).
        if self.sock:
            for end in (lambda: self.sock.shutdown(socket.SHUT_RDWR), self.sock.close):
                try:
                    end()
                except OSError:
                    pass
            self.sock = None
        if self.proc:
            self.proc.kill()
            self.proc = None
        try:
            self.w and self.w.close()
        except OSError:
            pass
        self.r = self.w = self.q = None

    def read_message(self, timeout=None):
        """The next line from kiri as JSON; None when `timeout` passes."""
        if self.q is None:
            raise ToolError("kiri closed the connection")
        try:
            line = self.q.get(timeout=timeout)
        except queue.Empty:
            return None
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
        self.outside += [s for s in msg.get("outside") or [] if s not in self.outside]
        if "error" in msg:
            e = ToolError(msg["error"].get("message", "error"))
            e.code, e.data = msg["error"].get("code"), msg["error"].get("data")
            raise e
        return msg["result"]


def numbered(lines, first):
    """Lines with their numbers, as `kiri_read` shows them."""
    return "\n".join(f"{first + i:>6}\t{l}" for i, l in enumerate(lines))


class Bridge:
    def __init__(self, sock_path=None, embed=None, log=None, tools=None, name=None, kiri_bin=None, fog=None, role="agent", commit_head=False):
        # kiri_commit on the local HEAD even on a shared editor (#141), for
        # experiments in a repository of their own (tools/agent_dogfood.py).
        self.commit_head = commit_head
        self.name = name or (f"lookout-{os.getpid()}" if role == "lookout" else None)
        self.role = role
        self.kiri = Kiri(sock_path, embed, self.name, role, kiri_bin=kiri_bin)
        # The tools offered (`--tools`); None: all of them. With `--fog
        # peer`, kiri_fog only joins, leaves and tells. A lookout has the
        # tools that read and kiri_report; nobody else has kiri_report.
        self.fog = fog
        mine = LOOKOUT_TOOLS if role == "lookout" else {t["name"] for t in TOOLS} - {"kiri_report"}
        self.tools = [PEER_FOG if fog == "peer" and t["name"] == "kiri_fog" else t for t in TOOLS
                      if t["name"] in mine and (tools is None or t["name"] in tools)]
        self.log = log          # file to note each tool call in (for experiments)
        self.watch = None       # a second connection, subscribed to changes
        self.seen = {}          # path -> version when last reported
        self.mine = {}          # path -> the hunks this agent made and has not committed
        self.git_dirs = {}      # directory -> whether it is in a git directory (#177)
        # path -> the last version of the file whose whole content was read
        # through this bridge. Subagents of one Claude Code share the bridge,
        # so kiri_write also takes the version the caller itself read.
        self.known = {}
        # This bridge's agent knows the fog is on (it brought or joined it,
        # or was told on its first edit in it, #123).
        self.fog_told = False
        # The client said in `initialize` that it has roots (#167).
        self.roots = False

    @staticmethod
    def path(args):
        return os.path.abspath(os.path.join(here(), os.path.expanduser(args["path"])))

    @staticmethod
    def take_roots(result):
        """The client's answer to `roots/list`: its first local directory is
        where the agent works (`here`)."""
        global ROOT
        for r in result.get("roots") or []:
            uri = r.get("uri") if isinstance(r, dict) else None
            if isinstance(uri, str) and uri.startswith("file://"):
                p = urllib.parse.unquote(urllib.parse.urlparse(uri).path)
                if os.path.isdir(p):
                    ROOT = p
                    return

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
        sock = self.kiri.sock_path
        session = f"shared (socket {os.path.abspath(sock)})" if sock else "private to you (kiri --embed): nobody else sees these files"
        return "\n".join(rows) + f"\n\non screen: {self.full(st, st['path'])}\nsession: {session}"

    def kiri_read(self, args):
        path = self.path(args)
        start = max(int(args.get("start_line") or 1), 1)
        params = {"path": path, "start": start - 1}
        if args.get("end_line") is not None:
            params["end"] = int(args["end_line"])
        r = self.kiri.call("get_lines", **params)
        end = args.get("end_line")
        if start == 1 and (end is None or len(r["lines"]) < int(end)):
            self.known[path] = r["version"]   # the whole file: kiri_write may replace it
        if not r["lines"]:
            return f"{path}: no lines in that range (version {r['version']})"
        return f"{numbered(r['lines'], r['start'] + 1)}\n\n({path}, lines {r['start'] + 1}-{r['start'] + len(r['lines'])}, version {r['version']})"

    def _saved(self, args, path, text):
        """`text`, after saving the file if the call asked for it."""
        if args.get("save"):
            self._save(path, text)
            return text + ", saved"
        return text

    def _save(self, path, done=None, force=False):
        """Save `path`. A file changed on disk since kiri read it is not
        written over (#231): said so, with what to do. `done`: what the call
        did before (an edit that went in, though not to disk)."""
        try:
            self.kiri.call("save", path=path, **({"force": True} if force else {}))
        except ToolError as e:
            if getattr(e, "code", None) != 409:
                raise
            raise ToolError((f"{done}, but not saved: " if done else "Not saved: ") + f"{e}. Something outside kiri wrote the file "
                            "(a formatter, a code generator, git). Do not write files with the shell while kiri has them open: "
                            "what is in the editor and what is on disk now differ, and saving would undo one of them. Tell the "
                            "person, and ask which to keep; kiri_save with `force` writes the editor's text over the disk's "
                            "(a formatter's result goes in with kiri_write instead).") from None

    @staticmethod
    def _pos(text, index):
        """kiri's position (line and column in characters) of a string index."""
        line = text.count("\n", 0, index)
        return {"line": line, "col": index - (text.rfind("\n", 0, index) + 1)}

    def _apply(self, path, text, spans, seen=None):
        """Replace `spans` ((start, end, new) by string index into `text`,
        the file as just read) in one step: all of them, or none."""
        spans = [(a, z, self._as_kiri(new)) for a, z, new in spans]
        edits = [{"start": self._pos(text, a), "end": self._pos(text, z), "text": new, "expect": text[a:z]} for a, z, new in spans]
        try:
            r = self.kiri.call("edits", path=path, edits=edits)
        except ToolError as e:
            if getattr(e, "code", None) == 409:
                raise ToolError("the text changed while this edit was on its way (someone else edited it). Nothing was changed: read the file again")
            raise
        after = text
        for a, z, new in sorted(spans, reverse=True):
            after = after[:a] + new + after[z:]
        self._remember(path, text, after, r)
        self._edited(path, seen, r["version"])
        return r

    # ---- what this agent changed, for kiri_commit -------------------------

    @staticmethod
    def _lines(text):
        return [] if text == "" else text.split("\n")

    @staticmethod
    def _as_kiri(text):
        """`text` as kiri keeps it: kiri turns CR LF into LF in the text an
        edit puts in (rpc.rs `apply_edits`). The tools send it so already, so
        that the change noted for kiri_commit is the one in the editor: a CR
        left in a noted line did not match the editor, and the next edit of
        those lines was noted as one on someone else's change (#205)."""
        return text.replace("\r\n", "\n")

    def _edited(self, path, seen, now):
        """This agent changed `path` from version `seen` (read just before)
        to `now`. If it knew the whole file at `seen`, it knows it at `now`."""
        if self.known.get(path) == seen:
            self.known[path] = now

    @staticmethod
    def _hunk(base, s, old, new):
        """A hunk replacing `old` at line index `s` of `base` (the text
        without this agent's changes) with `new`, with three lines of
        context on each side. `bof` / `eof`: the context reaches the start /
        end of the file."""
        e = s + len(old)
        return {"line": s + 1, "pre": base[max(0, s - 3):s], "old": old, "new": new, "post": base[e:e + 3], "bof": s <= 3, "eof": e + 3 >= len(base)}

    def _locate(self, lines, hunks):
        """Where the new lines of each hunk are in `lines` (the editor now),
        as [start, end) or None; None for all if two would overlap."""
        spans = []
        for h in hunks:
            i = self._place(lines, {**h, "old": h["new"]}, 0)
            spans.append(None if i is None else (i, i + len(h["new"])))
        found = sorted(x for x in spans if x)
        if any(a[1] > b[0] or (a[0] == b[0] and a != b) for a, b in zip(found, found[1:])):
            return [None] * len(hunks)
        return spans

    def _anchor(self, now, hunks):
        """The hunks with their context taken again from `now` (the editor
        at commit time) with this agent's changes taken out: the lines
        around a change when it was made may since have had others' lines
        put next to them, and only the lines around it now tell where it
        goes. A hunk not found in `now` keeps the context it had. Also
        returns that text (the editor without this agent's changes)."""
        spans = self._locate(now, hunks)
        base, k, where = [], 0, {}
        # Ordered by place only: two hunks that only removed lines can be at
        # the same place, and the hunks themselves (dicts) do not compare.
        for s1, s2, h in sorted(((sp[0], sp[1], h) for h, sp in zip(hunks, spans) if sp), key=lambda x: x[:2]):
            base += now[k:s1]
            where[id(h)] = len(base)
            base += h["old"]
            k = s2
        base += now[k:]
        return [self._hunk(base, where[id(h)], h["old"], h["new"]) if id(h) in where else h for h in hunks], base

    @staticmethod
    def _to_head(base, head):
        """From a line index of `base` (the editor without this agent's
        changes) to about where that line is in `head` (HEAD's lines). The
        two differ by others' changes not committed yet, so a line number of
        the editor is no place in HEAD: in a file of stubbed functions, the
        change to one of them went to the last one (#217)."""
        if base is None:
            return lambda x: x
        blocks = [b for b in difflib.SequenceMatcher(None, base, head, autojunk=False).get_matching_blocks() if b.size]

        def to(x):
            at = 0
            for a, b, size in blocks:
                if a <= x < a + size:
                    return b + x - a
                if a + size <= x:
                    at = b + size + (x - a - size)
                else:
                    return min(at, b)
            return min(at, len(head))
        return to

    def _remember(self, path, before, after, result=None):
        """Note the change from `before` to `after` (the file around this
        agent's edit). A change that touches lines this agent changed
        before is merged with that change, so that what is kept is the net
        change: an edit and its undoing leave nothing. Not under the deep
        fog (`result` of the edit says): then nobody commits on their own."""
        if result and result.get("deepfog"):
            return
        # A file in a git directory (the pull request's draft, .git/kiri/pr/,
        # #123) is written with these tools but never committed (#177).
        if self._in_git_dir(path):
            return
        a, b = self._lines(before), self._lines(after)
        ops = [op[1:] for op in difflib.SequenceMatcher(None, a, b, autojunk=False).get_opcodes() if op[0] != "equal"]
        if not ops:
            return
        hunks = self.mine.get(path, [])
        spans = self._locate(a, hunks)
        # Groups of intervals of `a` to rebuild: this edit's changes, and the
        # earlier changes of this agent they touch (overlap, or meet).
        items = sorted([(i1, i2, None) for i1, i2, _, _ in ops] + [(sp[0], sp[1], h) for h, sp in zip(hunks, spans) if sp], key=lambda x: (x[0], x[1]))
        groups = []
        for it in items:
            if groups and it[0] <= max(x[1] for x in groups[-1]):
                groups[-1].append(it)
            else:
                groups.append([it])
        groups = [g for g in groups if any(x[2] is None for x in g)]   # earlier changes this edit does not touch stay as they are
        merged = {id(x[2]) for g in groups for x in g if x[2] is not None}

        def to_b(x, end):
            """Index `x` of `a` (a group boundary) in `b`."""
            d = 0
            for i1, i2, j1, j2 in ops:
                if i2 <= x if end else i2 < x:
                    d = j2 - i2
            return x + d

        # The text without this agent's changes, and where an index of `a` is in it.
        located = sorted(((sp[0], sp[1], h) for h, sp in zip(hunks, spans) if sp), key=lambda x: x[:2])
        base, k = [], 0
        for s1, s2, h in located:
            base += a[k:s1] + h["old"]
            k = s2
        base += a[k:]

        def to_base(x):
            return x + sum(len(h["old"]) - (s2 - s1) for s1, s2, h in located if s2 <= x)

        out = [h for h in hunks if id(h) not in merged]
        for g in groups:
            m1, m2 = min(x[0] for x in g), max(x[1] for x in g)
            old, k = [], m1
            for s1, s2, h in sorted((x for x in g if x[2] is not None), key=lambda x: x[0]):
                old += a[k:s1] + h["old"]
                k = s2
            old += a[k:m2]
            new = b[to_b(m1, False):to_b(m2, True)]
            if old != new:
                out.append(self._hunk(base, to_base(m1), old, new))
        out.sort(key=lambda h: h["line"])
        if out:
            self.mine[path] = out
        else:
            self.mine.pop(path, None)

    @staticmethod
    def _place(lines, h, shift):
        """Where hunk `h` goes in `lines`: the index of its old lines, found
        by them and their context (less of it if need be, as `patch` does).
        None if they are not there."""
        old, n = h["old"], len(h["old"])
        if not lines:
            return None if old else 0   # a new or empty file: only lines to add fit
        # Lines of context before and after to insist on, from most to none:
        # a neighbouring line may be someone else's uncommitted change.
        for before, after in ((3, 3), (1, 1), (0, 1), (1, 0), (0, 0)):
            pre, post = (h["pre"][-before:] if before else []), h["post"][:after]
            found = [i for i in range(len(lines) - n + 1)
                     if lines[i:i + n] == old and lines[max(0, i - len(pre)):i] == pre and lines[i + n:i + n + len(post)] == post]
            if len(found) == 1 and (old or pre or post):
                return found[0]
            if found and (pre or post):
                return min(found, key=lambda i: abs(i - (h["line"] - 1 + shift)))
        return None  # not there, or (bare lines that occur several times) no way to tell where

    @staticmethod
    def _exactly(lines, pre, body, post, bof, eof):
        """Whether `pre`, `body` and `post` stand together in `lines` (at the
        start / end of it when `bof` / `eof`)."""
        n = len(pre) + len(body) + len(post)
        want = pre + body + post
        starts = [0] if bof else range(len(lines) - n + 1)
        return any(lines[i:i + n] == want and (not eof or i + n == len(lines)) for i in starts)

    def _reverted(self, lines, h):
        """Whether hunk `h` has been taken back in `lines` (the editor now):
        what it replaced is back, with all its context, and what it put there
        is not. A change that someone else changed again is not taken back:
        it stays (and so does one whose surroundings changed)."""
        if h["old"] == h["new"]:
            return False
        bof, eof = h.get("bof", False), h.get("eof", False)
        return self._exactly(lines, h["pre"], h["old"], h["post"], bof, eof) and not self._exactly(lines, h["pre"], h["new"], h["post"], bof, eof)

    def _in_git_dir(self, path):
        """Whether `path` is in a git directory (`.git/`), where files are
        written but never committed. Asked of git once per directory."""
        d = os.path.dirname(os.path.abspath(path))
        known = self.__dict__.setdefault("git_dirs", {})
        if d not in known:
            r = subprocess.run(["git", "-C", d, "rev-parse", "--is-inside-git-dir"], capture_output=True, text=True)
            known[d] = r.returncode == 0 and r.stdout.strip() == "true"
        return known[d]

    @staticmethod
    def _toplevel(path):
        """The work tree `path` is in (its real path), or None."""
        r = subprocess.run(["git", "-C", os.path.dirname(os.path.abspath(path)), "rev-parse", "--show-toplevel"],
                           capture_output=True, text=True)
        return os.path.realpath(r.stdout.strip()) if r.returncode == 0 and r.stdout.strip() else None

    def _git(self, root, *args, data=None, env=None, check=True):
        r = subprocess.run(["git", "-C", root, *args], input=data, capture_output=True, env={**os.environ, **(env or {})})
        if check and r.returncode:
            raise ToolError(f"git {args[0]} failed: {r.stderr.decode(errors='replace').strip()}")
        return r

    def _agents_in(self, root, rels):
        """The other agents whose last file is one of `rels` (paths in the
        work tree `root`), by name; none on an editor of your own."""
        if not self.shared():
            return []
        try:
            st, rows = self.kiri.call("state"), self.kiri.call("agents")["agents"]
        except ToolError:
            return []
        want = {os.path.realpath(os.path.join(root, r)) for r in rels}
        me = self.name or f"agent-{os.getpid()}"
        return [a["name"] or f"connection {a['connection']}" for a in rows
                if a.get("role") in ("agent", "resident") and a.get("file") and a.get("name") != me
                and os.path.realpath(self.full(st, a["file"])) in want]

    def _fog_on(self):
        try:
            return bool(self.kiri.call("state").get("deepfog"))
        except ToolError:
            return False

    def kiri_commit(self, args):
        if self._fog_on():
            raise ToolError("Nothing was committed: the session is in deep fog. Nobody commits on their own in it; all the changes are "
                            "committed together when it clears.")
        message = args["message"].strip()
        if not message:
            raise ToolError("the commit message is empty")
        only = {os.path.abspath(os.path.join(here(), os.path.expanduser(p))) for p in args.get("paths") or []}
        mine = {p: h for p, h in self.mine.items() if h and (not only or p in only)}
        # Changes kept before files in a git directory were left out (#177):
        # left out now, and forgotten.
        in_git = [p for p in mine if self._in_git_dir(p)]
        for p in in_git:
            del mine[p]
            self.mine.pop(p, None)
        # Files deleted in this commit: only as HEAD has them (checked again
        # in _commit, on the HEAD it commits on), never a file being edited.
        gone = []
        for p in args.get("remove") or []:
            a = os.path.abspath(os.path.join(here(), os.path.expanduser(p)))
            if a not in gone:
                gone.append(a)
            mine.pop(a, None)
        if gone:
            st = self.kiri.call("state")
            for b in st.get("buffers") or []:
                if b.get("path") and b.get("modified") and os.path.abspath(os.path.join(st.get("cwd") or here(), b["path"])) in gone:
                    raise ToolError(f"Nothing was committed: {b['path']} has unsaved changes in the editor, so it is not removed")
        if not mine and not gone:
            raise ToolError("nothing to commit: you have made no changes with these tools since your last commit"
                            + (f" (only to {', '.join(in_git)}, in the git directory: never committed)" if in_git else ""))
        # Changes of mine that are no longer in the editor, because the user
        # (or someone) undid them, are not committed.
        undone, bases, nows = [], {}, {}
        for p in list(mine):
            now = nows[p] = self._lines(self.kiri.call("get_text", path=p)["text"])
            kept = []
            for h in mine[p]:
                if self._reverted(now, h):
                    undone.append(f"{os.path.basename(p)} near line {h['line']}")
                else:
                    kept.append(h)
            self.mine[p] = kept
            mine[p], bases[p] = self._anchor(now, kept)
            if not kept:
                del mine[p]
        note = f" Not committed, because they were undone in the editor: your changes at {', '.join(undone)}." if undone else ""
        if in_git:
            note += f" Not committed, being in the git directory: {', '.join(in_git)}."
        # Changes of your own that `paths` leaves out (#216): an agent that
        # forgets one leaves it for nobody to commit, and whoever edits on
        # top of it waits for a commit that never comes.
        if only:
            out = sorted(os.path.relpath(p, here()) for p, h in self.mine.items() if h and p not in only)
            if out:
                note += f" Not committed, not being in `paths`: your changes to {', '.join(out)}."
        if not mine and not gone:
            raise ToolError("nothing to commit: your changes were undone in the editor" + (f" ({', '.join(undone)})" if undone else ""))
        # The repository: that of the first file in a work tree (each file is
        # asked, not just the first); a file of none, or of another, is
        # refused below.
        tops = {p: self._toplevel(p) for p in [*mine, *gone]}
        first = next((p for p, t in tops.items() if t), None)
        if first is None:
            raise ToolError(f"{next(iter(tops))} is not in a git repository")
        root = tops[first]
        rels = {}
        for p in [*mine, *gone]:
            rel = os.path.relpath(os.path.realpath(p), root)
            if rel.startswith(".."):
                raise ToolError(f"{p} is outside the repository {root}: commit it separately with `paths`")
            rels[p] = rel
        gone = {p: rels[p] for p in gone}
        # Files git ignores and HEAD does not have (#230): never committed
        # (`git add` would refuse them too; a person adds one with -f).
        # Left out, and forgotten, as the git directory's are.
        ignored = self._ignored(root, [rels[p] for p in mine])
        if ignored:
            for p in [p for p in mine if rels[p] in ignored]:
                del mine[p]
                self.mine.pop(p, None)
            said = ", ".join(sorted(ignored))
            if not mine and not gone:
                raise ToolError(f"Nothing was committed: git ignores {said}, and HEAD does not have them, so they are never "
                                "committed (your changes to them are forgotten; if one belongs in the repository, ask the "
                                "person to `git add -f` it)")
            note += (f" Not committed, being ignored by git and not in HEAD: {said} (your changes to them are forgotten; if "
                     "one belongs in the repository, ask the person to `git add -f` it).")
        # On a shared editor (#141, #145): onto the branch checked out (on
        # the remote's default branch, a new one made there), pushed, with
        # its draft pull request; under a lock, so that the agents' commits
        # go on one after another.
        shared = (not self.commit_head and self.shared()
                  and self._git(root, "remote", "get-url", "origin", check=False).returncode == 0)   # a repository with no remote: HEAD
        if shared:
            # The repository's own rules (#201): with push false, on the
            # checkout here (on the default branch, a new `branch` if it
            # gives one), nothing pushed and no pull request.
            fp = self._fog_pr_module()
            try:
                rules = fp.settings(fp.Repo(root))
                if not rules["push"] and "branch" in rules["given"]:
                    fp.branch_for(fp.Repo(root), rules["branch"], agent=self.agent_name(), remote_too=False)
            except fp.Fail as e:
                raise ToolError(f"Nothing was committed: {e}")
            if not rules["push"]:
                shared = False
        if not shared:
            return self._commit(root, mine, rels, args, message, note, None, gone, bases, nows)
        with self._pr_lock(root) as d:
            return self._commit(root, mine, rels, args, message, note, self._shared_target(root, d), gone, bases, nows)

    def _ignored(self, root, rels):
        """Of `rels` (paths in the work tree `root`), those git ignores
        and HEAD does not have (#230). A file HEAD has is committed as git
        would, ignored or not."""
        if not rels:
            return set()
        r = self._git(root, "check-ignore", "--no-index", "-z", "--stdin", data="\0".join(rels).encode(), check=False)
        if r.returncode not in (0, 1):
            raise ToolError(f"git check-ignore failed: {r.stderr.decode(errors='replace').strip()}")
        ignored = {p for p in r.stdout.decode(errors="replace").split("\0") if p}
        if not ignored:
            return set()
        r = self._git(root, "ls-tree", "-r", "-z", "--name-only", "HEAD", "--", *sorted(ignored), check=False)
        in_head = {p for p in r.stdout.decode(errors="replace").split("\0") if p} if r.returncode == 0 else set()
        return ignored - in_head

    @staticmethod
    def _taken_out(h, base, now, head):
        """The lines hunk `h` takes out that are in neither HEAD nor the
        editor now (runs of them, as they were), or []: someone else's
        change that this agent took out or changed (#219). If its owner
        still keeps it, their commit brings those lines to HEAD and `h`
        then goes in; if they took theirs back (their kiri_commit found it
        undone), nobody ever will. The bridge cannot tell which (it does not
        know the others' changes, #49), so this is only for the answer.
        `base`: the editor without this agent's changes (where `h` is
        anchored); `now`: the editor."""
        old, s = h["old"], h["line"] - 1
        if base is None or now is None or not old or base[s:s + len(old)] != old:
            return []
        in_head = set()
        for a, _, size in difflib.SequenceMatcher(None, base, head, autojunk=False).get_matching_blocks():
            in_head.update(range(a, a + size))
        runs, run = [], []
        for i in range(s, s + len(old)):
            if i not in in_head:
                run.append(base[i])
            elif run:
                runs.append(run)
                run = []
        if run:
            runs.append(run)
        if any(now[i:i + len(r)] == r for r in runs for i in range(len(now) - len(r) + 1)):
            return []   # still there: whoever keeps them may commit them
        return runs

    def _commit(self, root, mine, rels, args, message, note, target, gone=None, bases=None, nows=None):
        """kiri_commit's commit, on HEAD; pushed, with its part in the draft
        pull request, when there is a `target` (a shared editor). `gone`: the
        files it deletes (path: path in the repository). `bases`: per file,
        the editor's text without this agent's changes (where the hunks'
        line numbers count); `nows`: per file, the editor's text."""
        gone, bases, nows = gone or {}, bases or {}, nows or {}
        # A change of mine that sits on someone else's uncommitted change has
        # to wait for their commit: keep trying for `wait_seconds`.
        deadline = time.time() + float(args.get("wait_seconds") or 0)
        races = 0
        filemode = self._git(root, "config", "--bool", "core.fileMode", check=False).stdout.decode().strip() != "false"
        while True:
            head = self._git(root, "rev-parse", "HEAD").stdout.decode().strip()
            files, problems, orphans = {}, [], []
            for p, hunks in mine.items():
                rel = rels[p]
                shown = self._git(root, "show", f"{head}:{rel}", check=False)
                existed = shown.returncode == 0
                raw = shown.stdout.decode("utf-8", errors="replace") if existed else ""
                crlf = "\r\n" in raw
                base = raw.replace("\r\n", "\n")
                lines = self._lines(base[:-1] if base.endswith("\n") else base)
                # Find every place in HEAD as it is, then apply from the
                # bottom up, so that one change does not move the next.
                placed = []
                to_head = self._to_head(bases.get(p), lines)
                for h in hunks:
                    i = self._place(lines, h, to_head(h["line"] - 1) - (h["line"] - 1))
                    if i is None:
                        what = (h["old"] or h["new"] or [""])[0].strip()[:60]
                        problems.append(f"{rel}: your change near line {h['line']} (\"{what}\") was made on top of text that is not committed yet")
                        runs = self._taken_out(h, bases.get(p), nows.get(p), lines)
                        if runs:
                            gone_what = next((x.strip() for r in runs for x in r if x.strip()), "")[:60]
                            orphans.append((rel, h["line"], gone_what))
                        break
                    placed.append((i, h["line"], h))
                placed.sort(key=lambda x: (x[0], x[1]))
                if any(i1 + len(h1["old"]) > i2 for (i1, _, h1), (i2, _, _) in zip(placed, placed[1:])):
                    problems.append(f"{rel}: your changes overlap where they would go: the text around them is not committed yet")
                if problems:
                    break
                for i, _, h in reversed(placed):
                    lines[i:i + len(h["old"])] = h["new"]
                mode = self._git(root, "ls-tree", head, "--", rel).stdout.decode().split()[0] if existed else "100644"
                # As `git add` does: executable when the file on the disk is
                # (a script made with kiri_write and chmod +x went in as
                # 100644: hub/bin/kiri-hub), unless core.fileMode is false.
                if filemode and mode in ("100644", "100755") and os.path.isfile(p):
                    mode = "100755" if os.stat(p).st_mode & 0o100 else "100644"
                eol = "\r\n" if crlf else "\n"
                files[rel] = (mode, (eol.join(lines) + (eol if lines and (not existed or base.endswith("\n") or base == "") else "")).encode())
            removed = []
            for p, rel in gone.items():
                if problems:
                    break
                ls = self._git(root, "ls-tree", head, "--", rel).stdout.decode().split()
                if not ls:
                    continue   # not in HEAD: removed already, or never committed
                if ls[1] != "blob":
                    problems.append(f"{rel}: not a file in HEAD")
                elif os.path.lexists(p) and (os.path.islink(p) or not os.path.isfile(p)
                                             or self._git(root, "hash-object", "--", rel).stdout.decode().strip() != ls[2]):
                    problems.append(f"{rel}: the file on disk is not as HEAD has it (someone's uncommitted change), so it is not removed")
                else:
                    removed.append(rel)
            if problems:
                if time.time() < deadline:
                    time.sleep(0.5)
                    continue
                waited = f" (waited {float(args.get('wait_seconds')):g} seconds)" if args.get("wait_seconds") else ""
                # Waited, and refused where it was refused after the last
                # wait too: perhaps two agents changed one place in turn, each
                # on the other's uncommitted change. Nobody commits the other's
                # change (2026-11-19), so no wait ends that (#206).
                stuck = tuple(problems) if args.get("wait_seconds") else None
                again, self.stuck = stuck is not None and stuck == getattr(self, "stuck", None), stuck
                # Lines you took out that are gone from the editor too (#219):
                # nobody may ever commit them; say so, and what to do then.
                gone_note = ""
                if orphans:
                    where = ", ".join(f"{rel} near line {line}" + (f' ("{w}")' if w else "") for rel, line, w in orphans)
                    gone_note = (f"\nAt {where}, the lines of someone else's that your change takes out (or changes) are not in the "
                                 "editor any more either. If whoever added them still has them to commit, their commit lets yours "
                                 "in. If they took theirs back (it was undone for them), nobody will ever commit those lines and no "
                                 "wait ends this: commit the rest with `paths` (all but "
                                 f"{', '.join(sorted({rel for rel, _, _ in orphans}))}), and tell the person which lines these are, "
                                 "for the person to commit.")
                if again:
                    rels = sorted({x.split(": ", 1)[0] for x in problems})
                    there = self._agents_in(root, rels)
                    raise ToolError(
                        f"Nothing was committed{waited}.\n" + "\n".join(problems) + "\nYou waited for this before too, and that text is "
                        "still not committed. It is someone else's change (another agent's or the user's), and theirs may in turn sit on "
                        "yours, so that neither can go first: waiting more may not help. Commit the rest with `paths` (all but "
                        f"{', '.join(rels)}) and leave these changes uncommitted. Tell the person which files and lines they are, and that "
                        "another agent's changes are mixed with yours there: the person commits them, or decides with the other agent "
                        "who does." + (f" In these files now: {', '.join(there)}." if there else "") + gone_note + BY_A_PROGRAM
                    )
                raise ToolError(
                    f"Nothing was committed{waited}.\n" + "\n".join(problems) + "\nThat text is someone else's change (another agent's or the "
                    "user's). Your changes cannot be committed on their own until it is committed: call kiri_commit again with "
                    "`wait_seconds` (60, say) to wait for their commit." + gone_note + BY_A_PROGRAM
                )
            # A private index, so that agents committing at the same time do
            # not take each other's files; HEAD moves only if nobody else
            # moved it meanwhile.
            with tempfile.TemporaryDirectory() as tmp:
                env = {"GIT_INDEX_FILE": os.path.join(tmp, "index")}
                self._git(root, "read-tree", head, env=env)
                blobs = {}
                for rel, (mode, content) in files.items():
                    blobs[rel] = self._git(root, "hash-object", "-w", "--stdin", data=content).stdout.decode().strip()
                    self._git(root, "update-index", "--add", "--cacheinfo", f"{mode},{blobs[rel]},{rel}", env=env)
                for rel in removed:
                    self._git(root, "update-index", "--force-remove", "--", rel, env=env)
                tree = self._git(root, "write-tree", env=env).stdout.decode().strip()
            if tree == self._git(root, "rev-parse", f"{head}^{{tree}}").stdout.decode().strip():
                self._forget(mine)
                self._forget(gone)
                return f"nothing to commit: your changes are in {target['branch'] if target else 'HEAD'} already"
            commit = self._git(root, "commit-tree", tree, "-p", head, "-m", message).stdout.decode().strip()
            if target:
                if self._git(root, "push", "-q", target["remote"], f"{commit}:refs/heads/{target['branch']}", check=False).returncode:
                    races += 1   # the remote has more of the branch: up to it, and again on that
                    if races > 5:
                        raise ToolError(f"could not push to {target['branch']}: it kept moving, or the remote refused. Nothing was committed")
                    fp = self._fog_pr_module()
                    fp.sync_first(fp.Repo(root))
                    continue
            if self._git(root, "update-ref", "HEAD", commit, head, check=False).returncode:
                if target:
                    raise ToolError(f"{commit[:9]} was pushed to {target['branch']}, but HEAD moved here meanwhile (a commit made by "
                                    f"hand?), so HEAD is not on it: look at `git log`, then `python3 {FOG_PR} sync`")
                races += 1  # someone committed in between: do it again on their commit
                if races > 20:
                    raise ToolError("could not commit: HEAD kept moving (others are committing). Try again")
                continue
            for rel, (mode, _) in files.items():   # the real index follows (best effort: it may be locked)
                for _ in range(20):
                    if self._git(root, "update-index", "--add", "--cacheinfo", f"{mode},{blobs[rel]},{rel}", check=False).returncode == 0:
                        break
                    time.sleep(0.05)
            for rel in removed:   # off the real index and the disk (best effort too)
                for _ in range(20):
                    if self._git(root, "update-index", "--force-remove", "--", rel, check=False).returncode == 0:
                        break
                    time.sleep(0.05)
                try:
                    os.remove(os.path.join(root, rel))
                except FileNotFoundError:
                    pass
            what = ", ".join([*sorted(files), *(f"{rel} (removed)" for rel in removed)])
            # What was refused after a wait stays so until a commit takes its
            # file: committing the rest first (`paths`) is what #206's answer
            # asks for, and the wait after it is the same wait (#216).
            if {x.split(": ", 1)[0] for x in getattr(self, "stuck", None) or ()} & {*files, *removed}:
                self.stuck = None
            self._forget(mine)
            self._forget(gone)
            unsaved = []
            for p in mine:
                try:
                    self.kiri.call("save", path=p)
                except ToolError as e:
                    if getattr(e, "code", None) == 409:
                        unsaved.append(os.path.relpath(p, here()))
            if unsaved:
                note += (f" Not written to disk, as something outside kiri wrote it since kiri read it (#231): {', '.join(unsaved)}; "
                         "the commit has your changes, the disk has the other text. Tell the person.")
            if target:
                fp = self._fog_pr_module()
                fp.track(fp.Repo(root), target["remote"], target["branch"])
                pr = self._draft_pr_locked(root, target, message, args.get("body"))
                synced = f" (First: {target['synced']}.)" if target.get("synced") else ""
                return (f"committed {commit[:9]} ({message.splitlines()[0]}) on {target['branch']} and pushed it; HEAD is on it: your "
                        f"changes to {what}. {pr} Changes by others stay uncommitted.{synced}{note}")
            return f"committed {commit[:9]} ({message.splitlines()[0]}): your changes to {what}. Changes by others stay uncommitted.{note}"

    def _forget(self, mine):
        for p in mine:
            self.mine.pop(p, None)

    @staticmethod
    def _gh(root, *a):
        try:
            return subprocess.run(["gh", *a], cwd=root, capture_output=True, text=True, timeout=60)
        except (OSError, subprocess.SubprocessError) as e:
            return subprocess.CompletedProcess(a, 1, "", str(e))

    @staticmethod
    def _fog_pr_module():
        """plugin/kiri_fog_pr.py, next to the bridge (#123, #145)."""
        sys.path.insert(0, os.path.dirname(FOG_PR))
        try:
            import kiri_fog_pr
        finally:
            sys.path.pop(0)
        return kiri_fog_pr

    def _shared_target(self, root, d):
        """The branch to commit on (#141, #145): the one checked out, after
        `sync` (which also leaves a merged one for the default branch). On
        the remote's default branch, a new `kiri/<date>` is made there and
        checked out (the same commit: no file changes)."""
        fp = self._fog_pr_module()
        try:
            repo = fp.Repo(root)
            rules = fp.settings(repo)
            branch, base, remote, said = fp.branch_for(repo, rules["branch"], agent=self.agent_name())
        except fp.Fail as e:
            raise ToolError(f"Nothing was committed: {e}")
        return {"remote": remote, "base": base, "branch": branch, "synced": said, "rules": rules,
                "draft": os.path.join(d, branch.replace("/", "%") + ".md")}

    def agent_name(self):
        """This bridge's name, as the parts of a description have it."""
        return self.name or f"agent-{os.getpid()}"

    @contextlib.contextmanager
    def _pr_lock(self, root):
        """`<git dir>/kiri/pr/`, locked against the other agents' bridges."""
        import fcntl
        common = self._git(root, "rev-parse", "--path-format=absolute", "--git-common-dir").stdout.decode().strip()
        d = os.path.join(common, "kiri", "pr")
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, "shared.lock"), "w") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            yield d

    def _draft_pr_locked(self, root, t, message, body):
        """Add this commit's part to the branch's description (a file outside
        the working tree, as the fog's, #123, which the agents may edit
        through kiri too), and open the draft pull request if there is none
        or put the description on it; what to say of it. Under `_pr_lock`."""
        fp = self._fog_pr_module()
        end = fp.END
        try:
            with open(t["draft"]) as f:
                text = f.read()
        except OSError:
            text = fp.template(fp.Repo(root))   # the repository's pull request template, if it has one (#201)
        first, _, rest = message.partition("\n")
        part = f"### {self.agent_name()}: {first}\n\n{(body or rest).strip() or '(no more said)'}\n\n"
        if self._draft_in_kiri(t["draft"]):
            unsaved = self._add_part_in_kiri(t["draft"], part, end, text)
            if unsaved:
                return unsaved
        else:
            text = text.replace(end, part + end) if end in text else text.rstrip("\n") + "\n\n" + part
            with open(t["draft"], "w") as f:
                f.write(text)
        view = self._gh(root, "pr", "view", t["branch"], "--json", "url,state")
        try:
            url = json.loads(view.stdout).get("url") if view.returncode == 0 else None
        except ValueError:
            url = None
        if url:
            edit = self._gh(root, "pr", "edit", url, "--body-file", t["draft"])
            said = "" if edit.returncode == 0 else f" (its description was not updated: {(edit.stderr or edit.stdout).strip()})"
            return f"The shared pull request {url} has your part{said}; description: {t['draft']}."
        pr = t["rules"]["pr"]
        made = self._gh(root, "pr", "create", *(["--draft"] if pr["draft"] else []), "--base", t["base"], "--head", t["branch"],
                        "--title", fp.fill(pr["title"], self.agent_name()), "--body-file", t["draft"])
        if made.returncode:
            return f"No pull request was opened ({(made.stderr or made.stdout).strip()}); the description is in {t['draft']}."
        kind, then = ("draft ", ", and it stays a draft for the person") if pr["draft"] else ("", "")
        return (f"Opened the shared {kind}pull request {made.stdout.strip().splitlines()[-1]} (description: {t['draft']}); the "
                f"other agents' commits go on the same branch{then}.")

    def _draft_in_kiri(self, draft):
        """Whether the description `draft` is open in kiri (#235): then the
        agents' edits to it are there, and a part goes in through kiri, not
        past it on the disk (where the buffer would not have it)."""
        st = self.kiri.call("state")
        want = os.path.realpath(draft)
        return any(b["path"] and os.path.realpath(self.full(st, b["path"])) == want for b in st["buffers"])

    def _add_part_in_kiri(self, draft, part, end, fallback):
        """Put `part` in the description `draft` through kiri, above its
        `end` line (or at its end), and save it: None, or why the pull
        request's description cannot be put up. Changes to the draft not
        saved yet go with it: the description is everyone's. `fallback`: the
        text for an empty buffer (the file as read, or the template)."""
        for _ in range(10):
            r = self.kiri.call("get_text", path=draft)
            text, v = r["text"], r["version"]

            def at(off):
                line = text.count("\n", 0, off)
                return {"line": line, "col": off - (text.rfind("\n", 0, off) + 1)}

            if not text.strip():
                new = fallback.replace(end, part + end) if end in fallback else fallback.rstrip("\n") + "\n\n" + part
                s, e, put = 0, len(text), new.rstrip("\n")
            elif end in text:
                s = e = text.index(end)
                put = part
            else:
                s, e = len(text.rstrip("\n")), len(text)
                put = "\n\n" + part.rstrip("\n")
            try:
                self.kiri.call("edit", path=draft, start=at(s), end=at(e), text=put, if_version=v)
                break
            except ToolError as err:
                if getattr(err, "code", None) != 409:
                    raise
        else:
            return f"Your part did not go into the description {draft}: it kept changing under kiri_commit; add it there yourself."
        try:
            self.kiri.call("save", path=draft)
        except ToolError as err:
            return (f"Your part is in the description in kiri ({draft}), but it was not written to disk ({err}), so the pull "
                    "request's description was not updated: tell the person.")
        return None

    def kiri_replace(self, args):
        path = self.path(args)
        pairs = args.get("edits")
        if pairs is None:
            if "old_text" not in args or "new_text" not in args:
                raise ToolError("give old_text and new_text, or edits")
            pairs = [{"old_text": args["old_text"], "new_text": args["new_text"]}]
        if not pairs:
            raise ToolError("edits is empty")
        got = self.kiri.call("get_text", path=path)
        text, seen = got["text"], got["version"]
        spans, problems = [], []
        for k, p in enumerate(pairs, 1):
            old = p["old_text"]
            where = [m.start() for m in re.finditer(re.escape(old), text)] if old else []
            if old == "":
                problems.append(f"edit {k}: old_text is empty (use kiri_insert to add lines)")
            elif not where:
                problems.append(f"edit {k}: old_text is not in the file (it may have been changed since you read it)")
            elif len(where) > 1:
                lines = ", ".join(str(text.count(chr(10), 0, i) + 1) for i in where[:8])
                problems.append(f"edit {k}: old_text occurs {len(where)} times (at lines {lines}): add surrounding text so that it occurs once")
            else:
                spans.append((where[0], where[0] + len(old), p["new_text"]))
        ordered = sorted(spans)
        if any(a[1] > b[0] for a, b in zip(ordered, ordered[1:])):
            problems.append("two edits overlap: merge them into one")
        if problems:
            raise ToolError("Nothing was changed.\n" + "\n".join(problems))
        r = self._apply(path, text, spans, seen)
        lines = ", ".join(str(text.count("\n", 0, a) + 1) for a, _, _ in ordered[:30])
        return self._saved(args, path, f"replaced {len(spans)} piece(s) of {path} at line(s) {lines} (now {r['line_count']} lines, version {r['version']})")

    def kiri_substitute(self, args):
        path = self.path(args)
        try:
            rx = re.compile(args["pattern"], re.MULTILINE)
        except re.error as e:
            raise ToolError(f"bad regular expression: {e}")
        got = self.kiri.call("get_text", path=path)
        text, seen = got["text"], got["version"]
        matches = list(rx.finditer(text))
        lines = [text.count("\n", 0, m.start()) + 1 for m in matches]
        shown = ", ".join(map(str, lines[:40])) + (" ..." if len(lines) > 40 else "")
        if not matches:
            raise ToolError("no match: nothing was changed")
        want = args.get("count")
        if want is not None and int(want) != len(matches):
            raise ToolError(f"{len(matches)} matches, not {want}: nothing was changed. They are at lines {shown}")
        try:
            spans = [(m.start(), m.end(), m.expand(args["replacement"])) for m in matches]
        except (re.error, IndexError) as e:
            raise ToolError(f"bad replacement: {e}")
        r = self._apply(path, text, spans, seen)
        return self._saved(args, path, f"replaced {len(spans)} match(es) in {path} at line(s) {shown} (now {r['line_count']} lines, version {r['version']})")

    def kiri_edit(self, args):
        path = self.path(args)
        start, end = int(args["start_line"]), int(args["end_line"])
        if start < 1 or end < start:
            raise ToolError("need 1 <= start_line <= end_line (use kiri_insert to add lines without replacing any)")
        new = self._as_kiri(args["new_text"])
        lines = [] if new == "" else new.split("\n")
        got = self.kiri.call("get_text", path=path)
        before, seen = self._lines(got["text"]), got["version"]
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
        self._remember(path, "\n".join(before), "\n".join(before[:start - 1] + lines + before[end:]), r)
        self._edited(path, seen, r["version"])
        return self._saved(args, path, f"replaced lines {start}-{end} of {path} with {len(lines)} line(s) (now {r['line_count']} lines, version {r['version']})")

    def kiri_insert(self, args):
        path, line = self.path(args), int(args["line"])
        new = self._as_kiri(args["text"])
        got = self.kiri.call("get_text", path=path)
        text, seen = got["text"], got["version"]
        count = 0 if text == "" else text.count("\n") + 1
        if line < 1 or line > count + 1:
            raise ToolError(f"line {line} is out of range: the file has {count} lines (use {count + 1} to append)")
        if 0 < count and line <= count and new.endswith("\r"):
            new = new[:-1]   # kiri puts a newline after the lines, and that CR LF becomes LF too
        lines = new.split("\n")
        if count == 0:
            # An empty buffer is one empty line to the RPC: replace it.
            r = self.kiri.call("set_lines", path=path, start=0, end=1, lines=lines)
        else:
            r = self.kiri.call("set_lines", path=path, start=line - 1, end=line - 1, lines=lines)
        before = self._lines(text)
        self._remember(path, text, "\n".join(before[:line - 1] + lines + before[line - 1:]), r)
        self._edited(path, seen, r["version"])
        return self._saved(args, path, f"inserted {len(lines)} line(s) before line {line} of {path} (now {r['line_count']} lines, version {r['version']})")

    def kiri_write(self, args):
        path, content = self.path(args), self._as_kiri(args["content"])
        got = self.kiri.call("get_text", path=path)
        text, version = got["text"], got["version"]
        if text != "":
            # The caller's own version first: through a shared bridge,
            # `known` may be what another subagent read or wrote.
            want = args.get("version")
            changed = (f"Nothing was written: the file changed after you last read it (someone else edited it; it is at version "
                       f"{version} now). Read it again and write again, or change only your part with kiri_replace.")
            if want is not None and int(want) != version:
                raise ToolError(changed)
            if self.known.get(path) != version:
                if path in self.known:
                    raise ToolError(changed)
                raise ToolError("Nothing was written: read the whole file with kiri_read first (a write replaces everything in it).")
            if want is None:
                raise ToolError(f"Nothing was written: pass in `version` the version of the file your content is based on (kiri_read "
                                f"shows it, and so does the answer of your own edits). It is at version {version} now.")
        new = content[:-1] if content.endswith("\n") else content   # the editor holds no final newline
        lines = self._lines(new)
        count = 0 if text == "" else text.count("\n") + 1
        try:
            r = self.kiri.call("set_lines", path=path, start=0, end=max(count, 1), lines=lines, if_version=version)
        except ToolError as e:
            if getattr(e, "code", None) == 409:
                raise ToolError("Nothing was written: the file changed while the write was on its way (someone else edited it). Read it again.")
            raise
        self._remember(path, text, new, r)
        self.known[path] = r["version"]
        return self._saved(args, path, f"wrote {len(lines)} line(s) to {path} (version {r['version']})")

    def kiri_fog(self, args):
        action = args.get("action", "status")
        allowed = ("join", "status", "leave") if self.fog == "peer" else ("enter", "status", "clear", "join", "leave")
        if action not in allowed:
            raise ToolError(f"action is {', '.join(allowed[:-1])} or {allowed[-1]}")
        params = {} if action == "status" else {action: True}
        if args.get("path") and action in ("enter", "status"):
            params["path"] = self.path(args)
        if action == "clear" and not args.get("force") and (busy := self.busy_others()):
            raise ToolError(f"Nothing was cleared: {', '.join(busy)} still at work on this editor, and their half-done changes would go "
                            "into the fog's commit. Clear when they are done (kiri_agents tells: waiting for the person), or with force: "
                            "true.")
        r = self.kiri.call("fog", **params)
        self.fog_told = action in ("enter", "join", "status") and bool(r.get("deepfog"))
        pr = self.fog_pr() if action in ("enter", "join", "leave", "clear") or (action == "status" and r.get("deepfog")) else None
        if action == "join":
            done = "Call kiri_fog with `leave` when your part is done."
            if r["brought"]:
                return f"joined the deep fog: you brought it, and its diff starts now. {done}" + ("" if pr else self.fog_pr_start())
            return f"joined the deep fog: {r['members']} member(s) now, you included. {done}" + (self.fog_pr_note(pr) or self.fog_pr_missing())
        if action == "leave" and not r["last"]:
            return f"left the deep fog; {r['members']} other member(s) still in it. The last one to leave checks and commits the whole change."
        rows = [f"{f['path']}\t+{f['added']} -{f['removed']}" for f in r["files"]]
        if action == "leave" and r["deepfog"]:
            head = ("you were the last to leave, but this fog was brought by someone else (`:set deepfog` or `enter`) and stays for "
                    "them to clear: do not commit. Deep fog is on")
        elif action == "leave":
            then = (f"then commit them on the fog's pull request ({pr['url']}) with `python3 {FOG_PR} finish --diff <the diff's file> "
                    "-m <message>` after writing its summary in the draft" if pr else
                    "then `git add` only these files and commit once for the whole change")
            head = ("you were the last to leave: the deep fog cleared. Now save these files, build, run the tests and fix what fails, "
                    f"{then} (if the tests cannot be made to pass, do not commit: tell the person what fails). Deep fog cleared")
        else:
            head = {"enter": "deep fog is on" if r["deepfog"] else "deep fog is off",
                    "status": "deep fog is on" if r["deepfog"] else "deep fog is off",
                    "clear": "deep fog cleared"}[action]
        out = head + (": nothing changed" if not rows else ". Changed since it came:\n" + "\n".join(rows))
        if action == "enter" and r["deepfog"]:
            out += "\n\n" + (self.fog_pr_note(pr) if pr else self.fog_pr_start()).strip()
        elif action == "status" and r["deepfog"]:
            out += "\n\n" + (self.fog_pr_note(pr) or self.fog_pr_missing()).strip()
        if r.get("diff"):
            fd, saved = tempfile.mkstemp(prefix="kiri-fog-", suffix=".diff")
            with os.fdopen(fd, "w") as f:
                f.write(r["diff"])
            out += f"\n\nThe diff is also in {saved}" + (f" (for `python3 {FOG_PR} finish --diff {saved}`)" if pr else "") + "."
            out += "\n\n" + r["diff"]
        elif r.get("diff_omitted"):
            out += f"\n\n(the diff is too large to show: {r['diff_omitted']})"
        return out

    def fog_pr(self):
        """The fog's pull request (#123) in kiri's working directory, if one was opened."""
        try:
            sys.path.insert(0, os.path.dirname(FOG_PR))
            from kiri_fog_pr import current
        except ImportError:
            return None
        finally:
            sys.path.pop(0)
        return current(self.kiri.call("state").get("cwd") or here())

    def no_pr(self):
        """What to say when the repository opens no pull requests (#201,
        push false in .kiri/git.json), else None."""
        try:
            sys.path.insert(0, os.path.dirname(FOG_PR))
            from kiri_fog_pr import settings_at
        except ImportError:
            return None
        finally:
            sys.path.pop(0)
        try:
            rules = settings_at(self.kiri.call("state").get("cwd") or here())
        except ToolError:
            return None
        if rules and not rules["push"]:
            return (" This repository opens no pull requests (push: false in .kiri/git.json): whoever clears the fog commits "
                    "its diff with git, the files in it only.")
        return None

    def fog_pr_start(self):
        return self.no_pr() or (
            f" To open a branch and a draft pull request for the fog, in which everyone who changes something writes their "
            f"part: `python3 {FOG_PR} start` (the deep-fog skill; the pull request is the fog's, named when it is finished).")

    def fog_pr_missing(self):
        """For a session that did not bring the fog (`:set deepfog`, someone
        else's `enter` or `join`), when it has no pull request: the person
        who brought it by hand was told nothing, and the draft is needed
        before the first member is done."""
        if (said := self.no_pr()):
            return said
        return (f" This fog has no draft pull request yet. Unless the person said not to, open it before anyone is done, for "
                f"everyone to write their part in: `python3 {FOG_PR} start` (the fog's, not one of your own; the deep-fog skill). If "
                "you cannot run commands, ask the person to.")

    @staticmethod
    def fog_pr_note(pr):
        if not pr:
            return ""
        return (f" This fog has a draft pull request, {pr['url']}: before you are done, write your part in {pr['draft']} through "
                "kiri (above its \"parts end\" line, with save: true; `Closes #N` for an issue your part settles) and keep the "
                "others' parts.")

    def fog_once(self):
        """The first edit of this bridge in a deep fog it did not bring or
        join: what it must know (#123). Mixing is the fog's way, so its
        changes go in the fog's commit like everyone's; it must not commit
        them or open a pull request of its own."""
        if not self._fog_on():
            self.fog_told = False
            return ""
        if self.fog_told:
            return ""
        self.fog_told = True
        pr = self.fog_pr()
        return ("\n\n(A deep fog is on in this editor: everyone's changes since it came go into one commit when it clears, these "
                "included. Do not commit them or open a pull request of your own." + (self.fog_pr_note(pr) or " Whoever brought "
                "the fog commits the whole change; tell the person what your part was." + self.fog_pr_missing()) + ")")

    def busy_others(self):
        """The other agents' sessions on this editor at work now (the state
        their hooks gave, #104), by name."""
        if not self.shared():
            return []
        mine, _ = agent_pid()
        out = []
        for a in self.kiri.call("agents")["agents"]:
            if a.get("state") != "working" or a["role"] != "agent" or (mine and a.get("agent_pid") == mine):
                continue
            if a["name"] and a["name"] == (self.name or f"agent-{os.getpid()}"):
                continue
            name = a["name"] or agent_label(a)
            out.append(name + (f" in cell {a['cell']}" if a.get("cell") and a["name"] else ""))
        return out

    def shared(self):
        """The socket of the session, if the editor is a shared one."""
        self.kiri.connect()
        return self.kiri.sock_path

    def kiri_agents(self, args):
        if not self.shared():
            return "only you: this editor is private to you (--embed)"
        rows, lookouts = [], []
        for a in self.kiri.call("agents")["agents"]:
            if a["role"] == "viewer":
                continue
            if a["role"] in LOOKOUT_ROLES:   # not an agent: it only looks (#102)
                n = len(a.get("report") or [])
                lookouts.append(f"{a['name'] or a['connection']} (a lookout)\t{n or 'no'} problem{'' if n == 1 else 's'} reported"
                                + (" (kiri_lookouts reads them)" if n else ""))
                continue
            if a.get("connection") is None:   # an agent's session whose bridge has not connected (#104)
                name, quiet = agent_label(a), "not connected yet"
            else:
                name, quiet = a["name"] or f"(no name, connection {a['connection']})", f"quiet for {a['idle_s']:g} s"
            me = " (you)" if a["name"] == (self.name or f"agent-{os.getpid()}") else ""
            fog = "\tin the deep fog" if a.get("fog") else ""
            state = f"\t{CLAUDE_STATES[a['state']]}" if a.get("state") in CLAUDE_STATES else ""
            rows.append(f"{name}{me}\t{quiet}\t{a['file'] or '-'}{fog}{state}")
        return f"{len(rows)} agent(s) connected now:\n" + "\n".join(rows + lookouts)

    def kiri_help(self, args):
        params = {k: args[k] for k in ("topic", "lang") if args.get(k)}
        r = self.kiri.call("help", **params)
        if "matches" in r:
            rows = [f"{'  '.join(m['names']) or m['title']}\t({m['file']}: {m['title']})" for m in r["matches"]]
            return f"{len(rows)} topics match; ask for one by a name:\n" + "\n".join(rows)
        return r["text"]

    def kiri_sketch(self, args):
        """The latest drawings of `.kiri/sketch/` (#261), or the one named:
        (the list as text, the pictures)."""
        cwd = self.kiri.call("state").get("cwd") or here()
        d = os.path.join(cwd, ".kiri", "sketch")
        try:
            files = [f for f in os.listdir(d) if os.path.splitext(f)[1].lower() in SKETCH_TYPES and os.path.isfile(os.path.join(d, f))]
        except OSError:
            files = []
        if not files:
            return ("no sketch yet in .kiri/sketch/: the person draws with :Draw in kiri (or kiri-hub draw), and saves with "
                    "Cmd-S in kiri-draw")
        files.sort(key=lambda f: (os.path.getmtime(os.path.join(d, f)), f), reverse=True)
        if args.get("name"):
            name = os.path.basename(args["name"])
            if name not in files:
                raise ToolError(f"no sketch {args['name']} in .kiri/sketch/: there are {', '.join(files[:10])}")
            shown = [name]
        else:
            shown = files[:max(1, min(int(args.get("count") or 1), 4))]
        pictures, said = [], []
        for f in shown:
            p = os.path.join(d, f)
            size = os.path.getsize(p)
            if size > SKETCH_MAX:
                said.append(f"{f}: too large to send ({size // 1000000} MB); read .kiri/sketch/{f} yourself")
                continue
            with open(p, "rb") as fh:
                data = base64.b64encode(fh.read()).decode()
            pictures.append({"type": "image", "data": data, "mimeType": SKETCH_TYPES[os.path.splitext(f)[1].lower()]})
            when = time.strftime("%Y-%m-%d %H:%M", time.localtime(os.path.getmtime(p)))
            said.append(f"{f} (drawn {when}): .kiri/sketch/{f}")
        rest = [f for f in files if f not in shown]
        text = "\n".join(said)
        if rest:
            text += f"\n\nolder ({len(rest)}), newest first: " + ", ".join(rest[:20]) + (" ..." if len(rest) > 20 else "")
        return text, pictures

    def kiri_lookouts(self, args):
        if not self.shared():
            return "no lookouts: this editor is private to you (--embed)"
        st = self.kiri.call("state")
        want = os.path.realpath(self.path(args)) if args.get("path") else None
        out = []
        for a in self.kiri.call("agents")["agents"]:
            if a["role"] not in LOOKOUT_ROLES:
                continue
            items = []
            for it in a.get("report") or []:
                path = self.full(st, it["path"]) if it.get("path") else None
                if want and (not path or os.path.realpath(path) != want):
                    continue
                where = ":".join(str(x) for x in (path, it.get("line"), it.get("col")) if x is not None) or "-"
                items.append(f"  {where}: {it.get('severity') or 'info'}: {it.get('text', '')}")
            name = a.get("name") or f"#{a['connection']}"
            state = f" ({CLAUDE_STATES[a['state']]})" if a.get("state") in CLAUDE_STATES else ""
            n = len(items)
            about = f" in {args['path']}" if want else ""
            out += [f"{name}{state}: {n or 'no'} problem{'' if n == 1 else 's'}{about}"] + items
        return "\n".join(out) if out else "no lookout is in this session"

    # ---- the language servers (#143) ----------------------------------

    def _lsp_on(self):
        """A private kiri is this agent's own: its language servers are
        turned on here. A shared one is the person's: it says if they are off."""
        if not self.shared() and not getattr(self, "lsp_on", False):
            self.kiri.call("ex", cmd="set lsp")
            self.lsp_on = True

    def kiri_diagnostics(self, args):
        self._lsp_on()
        params = {"path": self.path(args)} if args.get("path") else {}
        end = time.time() + float(args.get("wait_seconds", 20))
        # Ready twice in a row: a server starts its work (`cargo check`
        # after a save) a moment after it is given the text.
        streak = 0
        while True:
            r = self.kiri.call("lsp_diagnostics", **params)
            streak = streak + 1 if r["ready"] else 0
            if streak >= 2 or time.time() >= end:
                break
            time.sleep(0.3)
        st = self.kiri.call("state")
        rows = []
        for d in r["diagnostics"]:
            src = f" [{d['source']}]" if d.get("source") else ""
            msg = " ".join(d["message"].split("\n"))
            rows.append(f"{self.full(st, d['path'])}:{d['line'] + 1}:{d['col'] + 1}: {d['severity']}: {msg}{src}")
        busy = [f"{s['name']} ({s['progress'] or 'starting' if not s['ready'] else s['progress'] or 'at work'})" for s in r["servers"] if s["busy"] or not s["ready"]]
        about = f" in {args['path']}" if args.get("path") else ""
        head = f"{len(rows)} problem{'' if len(rows) == 1 else 's'}{about}" if rows else f"no problems{about}"
        if not r["ready"]:
            head += " so far: " + (f"still at work: {', '.join(busy)}" if busy else "the server has not answered the latest text yet") + "; ask again for the newest"
        return "\n".join([head] + rows)

    def kiri_lsp(self, args):
        self._lsp_on()
        path = self.path(args)
        line = int(args["line"]) - 1
        symbol, nth = args["symbol"], int(args.get("occurrence") or 1)
        what = args.get("what") or "definition"
        lines = self.kiri.call("get_text", path=path)["text"].split("\n")
        if not 0 <= line < len(lines):
            raise ToolError(f"line {line + 1} is outside {path} ({len(lines)} lines)")
        col = -1
        for _ in range(nth):
            col = lines[line].find(symbol, col + 1)
            if col < 0:
                raise ToolError(f"`{symbol}` is not on line {line + 1} {'' if nth == 1 else f'{nth} times '}of {path}: {lines[line]}")
        r = self.kiri.call("lsp_request", path=path, line=line, col=col, what=what)
        end = time.time() + float(args.get("wait_seconds", 20))
        while True:
            res = self.kiri.call("lsp_result", id=r["id"])
            if res["done"]:
                break
            if time.time() >= end:
                raise ToolError("the language server did not answer in time (it may still be reading the project): ask again")
            time.sleep(0.05)
        name = what.replace("_", " ")
        later = " (the server is still reading the project: ask again in a moment)" if res.get("busy") else ""
        if what == "hover":
            return res["hover"].strip() + (f"\n{later.strip()}" if later else "") if res["hover"].strip() else f"no information about `{symbol}`{later}"
        if not res["locations"]:
            return f"no {name} found for `{symbol}`{later}"
        st = self.kiri.call("state")
        rows = [f"{self.full(st, p['path'])}:{p['line'] + 1}:{p['col'] + 1}: {p['text']}" for p in res["locations"]]
        return f"{name} of `{symbol}`{later}:\n" + "\n".join(rows)

    def kiri_report(self, args):
        st = self.kiri.call("state")
        cwd = st.get("cwd") or here()
        items = []
        for it in args.get("items") or []:
            item = {k: it[k] for k in ("line", "col", "severity", "text") if it.get(k) is not None}
            if it.get("path"):
                full = os.path.abspath(os.path.join(cwd, os.path.expanduser(it["path"])))
                rel = os.path.relpath(full, cwd)
                item["path"] = full if rel.startswith("..") else rel
            items.append(item)
        self.kiri.call("report", items=items)
        return f"reported {len(items)} problem{'' if len(items) == 1 else 's'}" if items else "reported: nothing wrong now"

    def kiri_search(self, args):
        path = self.path(args)
        limit = int(args.get("limit") or 100)
        try:
            rx = re.compile(args["pattern"], re.MULTILINE)
        except re.error as e:
            raise ToolError(f"bad regular expression: {e}")
        text = self.kiri.call("get_text", path=path)["text"]
        all_lines = text.split("\n")
        hit = sorted({text.count("\n", 0, m.start()) for m in rx.finditer(text)})
        if not hit:
            return "no matches"
        more = f"\n({len(hit)} matching lines; the first {limit} are shown)" if len(hit) > limit else ""
        return "\n".join(f"{l + 1:>6}\t{all_lines[l]}" for l in hit[:limit]) + more

    def kiri_save(self, args):
        path = self.path(args)
        self._save(path, force=bool(args.get("force")))
        return f"saved {path}"

    def kiri_wait_changes(self, args):
        if not self.shared():
            raise ToolError("kiri_wait_changes needs a shared session (--socket); this editor is private to you")
        timeout = float(args.get("timeout_seconds") or 30)
        if self.watch is None:
            # Only watches: not one more agent in the list.
            self.watch = Kiri(self.kiri.sock_path, name=f"{self.name or f'agent-{os.getpid()}'} (watch)", role="viewer")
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
        if method is None:
            # An answer to the bridge's own request: the client's roots.
            if mid == ROOTS_ID:
                self.take_roots(msg.get("result") or {})
            return None
        if mid is None:
            # Initialized, or the roots changed: ask the client for them.
            if method in ("notifications/initialized", "notifications/roots/list_changed") and self.roots:
                return {"jsonrpc": "2.0", "id": ROOTS_ID, "method": "roots/list"}
            return None  # a notification
        def ok(result):
            return {"jsonrpc": "2.0", "id": mid, "result": result}
        if method == "initialize":
            asked = (msg.get("params") or {}).get("protocolVersion")
            self.roots = isinstance(((msg.get("params") or {}).get("capabilities") or {}).get("roots"), dict)
            return ok({
                "protocolVersion": asked if isinstance(asked, str) else PROTOCOL,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "kiri", "version": "0.3.0"},
                "instructions": (
                    "These tools read files through a kiri editor session that a person and agents are editing now, unsaved "
                    "changes included. You are a lookout: you change nothing (kiri refuses it), and tell what you find with "
                    "kiri_report, the whole list each time."
                ) if self.role == "lookout" else (
                    "These tools read and edit files through a kiri editor session that other agents and a person may be using at the "
                    "same time. Read with kiri_read. Change with kiri_replace (several changes in one call with `edits`) or "
                    "kiri_substitute (every match of a regular expression: renames, the same change in many places); kiri_edit and "
                    "kiri_insert work by line number; kiri_write writes a whole file (a new one, or one only you are editing). Each call takes time, so make all the changes of a file with as few calls as you "
                    "can, and pass `save: true` with the last one when the file on disk should change. An edit is refused when the "
                    "text it replaces has changed. Do not change these files with the shell (a formatter, a generator): put a "
                    "program's result in with kiri_write. Commit with kiri_commit only; when it refuses, tell the person rather than "
                    "commit with git. Do not make or switch branches yourself (git switch, git checkout, git stash): others' work is "
                    "in the same working tree. When the repository wants a branch of its own for your task, ask the person."
                ),
            })
        if method == "ping":
            return ok({})
        if method == "tools/list":
            # Under the deep fog nobody commits on their own: kiri_commit is
            # not offered (and is refused if it is called anyway). Only asked
            # when connected already: listing the tools starts no editor.
            fog = any(t["name"] == "kiri_commit" for t in self.tools) and self.kiri.r is not None and self._fog_on()
            return ok({"tools": [t for t in self.tools if not (fog and t["name"] == "kiri_commit")]})
        if method == "tools/call":
            p = msg.get("params") or {}
            name, args = p.get("name"), p.get("arguments") or {}
            fn = getattr(self, name, None) if name in {t["name"] for t in self.tools} else None
            if fn is None:
                return {"jsonrpc": "2.0", "id": mid, "error": {"code": -32602, "message": f"unknown tool: {name}"}}
            t = time.time()
            pictures = []
            try:
                text, failed = fn(args), False
            except ToolError as e:
                text, failed = str(e), True
            except (KeyError, ValueError, TypeError) as e:
                text, failed = f"bad arguments for {name}: {e!r}", True
            if isinstance(text, tuple):   # a tool that shows pictures too (kiri_sketch)
                text, pictures = text
            if not failed and name in FOG_EDITS:
                text += self.fog_once()
            if self.kiri.outside:
                # Files changed on disk under kiri (#234): kiri read again
                # those with no changes; the agent's earlier reads are out
                # of date either way.
                text += "\n\n" + "\n".join(f"(kiri: {s}.)" for s in self.kiri.outside)
                self.kiri.outside = []
            if self.kiri.private and self.kiri.r is not None:
                # Once: the agent (and the person, through it) learns that
                # its edits are not in the kiri on the screen (#112).
                text += (f"\n\n(No shared kiri session for {self.kiri.private}: using a private kiri. The person does not see "
                         "these edits; they reach the disk when saved.)")
                self.kiri.private = None
            if self.log:
                with open(self.log, "a") as f:
                    # "conflict": refused because of what someone else did (text
                    # that changed under the caller, or is not committed yet).
                    stale = ("conflict", "again", "not in the file", "not committed yet")
                    kind = "conflict" if failed and any(w in text for w in stale) else "error" if failed else "ok"
                    f.write(json.dumps({"t": round(t, 3), "ms": round((time.time() - t) * 1000, 1), "tool": name, "result": kind}) + "\n")
            return ok({"content": [{"type": "text", "text": text}] + pictures, "isError": failed})
        return {"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": f"method not found: {method}"}}


def main():
    ap = argparse.ArgumentParser(description="MCP bridge to a kiri editor session")
    g = ap.add_mutually_exclusive_group()
    g.add_argument("--socket", help="socket of a running `kiri --listen <socket>`")
    g.add_argument("--embed", metavar="KIRI", help="start a private `KIRI --embed` instead")
    ap.add_argument("--kiri", metavar="KIRI", help="with neither: the kiri to start when no session is found (default: kiri on PATH)")
    ap.add_argument("--log", metavar="FILE", help="append one JSON line per tool call (tool, time taken, ok / conflict / error)")
    ap.add_argument("--tools", metavar="LIST", help="offer only these tools, by name, comma-separated (e.g. kiri_read,kiri_replace,kiri_save)")
    ap.add_argument("--name", help="the name this agent goes by in the session (default: agent-<pid>)")
    ap.add_argument("--fog", choices=["peer"], help="peer: a session working as an equal of others (kiri_fog only joins, leaves and tells)")
    ap.add_argument("--commit-head", action="store_true", help="kiri_commit on the local HEAD even on a shared editor (not on the shared branch of the remote)")
    # `ghost` is the lookout's name of before #188 (cells and scripts that
    # say it still work).
    role = {"ghost": "lookout"}.get(os.environ.get("KIRI_ROLE"), os.environ.get("KIRI_ROLE"))
    ap.add_argument("--role", choices=["agent", "lookout", "ghost"], default=role if role == "lookout" else "agent",
                    help="lookout: only read, and tell what it finds with kiri_report (#102; ghost: the same, its name of before #188; default: agent, or KIRI_ROLE)")
    opts = ap.parse_args()
    if opts.role == "ghost":
        opts.role = "lookout"
    tools = None
    if opts.tools:
        tools = {t.strip() for t in opts.tools.split(",") if t.strip()}
        unknown = tools - {t["name"] for t in TOOLS}
        if unknown:
            ap.error(f"unknown tools: {', '.join(sorted(unknown))} (there are: {', '.join(t['name'] for t in TOOLS)})")
    # (The socket path is used as given: Unix socket paths are limited to
    # about 100 bytes, and a relative one may be the only one short enough.)
    bridge = Bridge(opts.socket, opts.embed, opts.log, tools, opts.name, opts.kiri, opts.fog, opts.role, opts.commit_head)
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

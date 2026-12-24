# kiri for programs and AI agents

kiri can be driven by other programs: an AI agent, a test, a window in the
browser. They talk to it in JSON lines (one request per line, one answer per
line). Several agents and a person can work in one session at once. Three
things hold whatever they do: no edit is lost (an edit is refused when its
text changed under it), no file breaks (the edits of one call go in
together), and the person can undo (`u` takes back agents' edits too, in
time order).

## Starting kiri for programs

### `--embed`

`kiri --embed` reads requests on its standard input and answers on its
standard output; there is no screen. One program owns it. Automatic features
meant for a person (lint on save, checking files changed outside when you
switch buffers or come back to the terminal) do not run. Each request still
checks the file it works on against the disk (see `path` below).

### `--listen`

`kiri --listen {socket}` opens the screen as usual and also listens on a Unix
socket, so that agents can join the session the person is in. Each
connection is one agent. kiri writes the session to
`$XDG_STATE_HOME/kiri/sessions/` so that the MCP bridge can find it.
The short form is `-l` (`kiri -l /tmp/k.sock main.py`). The socket is made
at that path: when something else is there (a file, a socket another kiri
listens on), kiri says so and does not start; it never replaces a file.
A socket left by a kiri that stopped is replaced. On quit, kiri removes the
socket only if it is still the one it made.

What kiri starts (`:!`, `:make`, Ghostty's splits) gets the socket's full
path in `KIRI_SOCKET`, and uses that session rather than looking for one by
directory: Claude Code's kiri plugin, `kiri --status`, the lookout. A kiri
that does not listen passes on no `KIRI_SOCKET`, not even the one it was
given.

### `:Listen`

`:Listen` starts listening after kiri has started. The socket is made as
`{pid}.sock` in a directory only you can enter (`$TMPDIR/kiri/`, else
`/tmp/kiri-{uid}/`); `:Listen {socket}` makes it at that path (as
`--listen` does). Already listening, it says on which socket. `:Claude` and
the Ghostty grid start listening when kiri does not yet. To listen always,
put `silent! Listen` in the kirirc (Neovim passes over it with `silent!`).
Not in a kiri without a screen (`--embed`, `--headless`).

### `--new`

Where there is `KIRI_SOCKET` (in a Ghostty split of a kiri that listens,
say), `kiri {files}` starts no new kiri: the files open in that kiri, and
Ghostty's focus goes to it. The kiri typed waits until none of the files is
in a window there (`:q`, `:bd`) or that kiri ends, so it can be the editor
of `git commit` (`Ctrl-C` stops waiting). `kiri --new {files}` starts a kiri
of its own all the same; so does a kiri with other arguments than files and
`+{line}` (`-c`, `-o`, `--clean`, ...), with no file, or when that kiri is gone.

### `--headless`

`kiri --headless` runs without a screen and without RPC: for `-c` commands
and `--keys` in scripts.

### `--keys`

`kiri --keys {keys}` types the keys (in `<Esc>` notation) after start-up, as
if typed.

### `--clean`

`kiri --clean` starts without reading the kirirc, as `-u NONE` does.

## The RPC

A request is `{"id": 1, "method": "edit", "params": {...}}`; the answer is
`{"id": 1, "result": ...}` or `{"id": 1, "error": {"code": ..., "message":
...}}`. Positions are `{"line", "col"}` from 0, `col` in characters. Every
call that changes text is one undo step. A position out of range is an
error (400): kiri never quietly clamps it, so an agent with an old view
finds out.

Calls that read or write take `path`: the buffer of that file, opened in the
background if it is not open (the windows stay as they are). Without `path`
the call is for the buffer on the screen.

Before such a call uses a buffer, kiri looks at its file (one `stat`), as
`:checktime` would: files change under kiri while nobody is at its screen
(`git switch`, a pull, a formatter). A file changed on disk is read again if
its buffer has no changes and `'autoread'` is on (one undo step); a buffer
with changes is kept, and writing it over the file is refused until someone
decides (`rpc-save` with `force`). Nothing is asked at the screen. Once for
each change, the answer (or the error) says so in `outside`, a list of
sentences beside `result`. In a build without the feature `gaslight`, kiri
does not look.

### `rpc-state`

The editor now: mode, buffers (path, version, modified), windows, cursor.

### `rpc-keys`

`{"keys": "dd"}` types keys. The user's mappings are not used unless
`"remap": true`: an agent's `J` means `J`.

### `rpc-ex`

`{"cmd": "%s/a/b/g"}` runs an Ex command. An error message is an error.

### `rpc-get_lines` `rpc-get_text`

Read lines `start` to `end` (not included), or the whole text, with the
buffer's version.

### `rpc-set_lines`

Replace lines `start` to `end` with `lines`. With `expect`, only if those
lines are still what the caller read.

### `rpc-edit` `rpc-insert`

`edit` replaces the text from `start` to `end` with `text`; `insert` puts
`text` at `at`. `expect` (on `edit`) is what the caller read in that range:
if the range holds something else now, the answer is 409 with what it holds
(`data`), and nothing changes. Changes elsewhere do not matter. `if_version`
is stricter: 409 if anything in the buffer changed.

### `rpc-edits`

Several edits in one call, positions as before any of them. If one is out
of range, does not hold its `expect`, or overlaps another, none goes in
(`data.index` says which). One undo step.

An insertion (`start` equal to `end`) overlaps a replacement only when it
is inside it: one at the place where a replacement starts goes before the
new text, one at the place where it ends goes after. Insertions at one
place go in the order given.

### `rpc-undo` `rpc-redo`

Take one step back (or forward) in a buffer's undo tree, as `u` (`Ctrl-R`)
does: the newest change first, whoever made it, an agent or the person.
`path` picks the buffer (the one on screen without it); `if_version` gives
409 if it changed since. Someone typing in that buffer has what they typed
so far made a step of its own first, and goes on typing. The answer has
`moved`: false when there was no step to take, which is not an error.

### `rpc-search`

`{"pattern": "..."}`: the matches, as `/` finds them (`\v` for Rust's regular
expressions).

### `rpc-open` `rpc-save`

Open a file (in the background with `"background": true`); write a buffer
(`"as"` for another name). A file changed on disk since it was read is not
written: 409 (`"force": true` writes over it). Nobody is asked at the
screen (#231).

### `rpc-set_cursor` `rpc-registers`

Move the cursor; read the registers.

### `rpc-quit`

Quit (`"force": true` drops changes).

### `rpc-subscribe`

On a `--listen` socket: from now on, a `changed` notification with the state
after each change.

### `rpc-hello` `rpc-agents`

`hello` tells the session who is connected (`name`, `role`: `agent`,
`viewer` for a window that only looks, `lookout` (`ghost`, its name before
#188, is taken as `lookout`), or `resident` for a
person editing on a screen other than kiri's, such as the hub's editor in a
browser: it writes as an agent does and is not counted as one). A bridge also
says which AI agent runs it: `agent_pid` (the pid of its process) and `agent`
(its kind, the name of its program: `claude`, `agy`, `codex`); `claude_pid`,
which bridges sent before, is taken as Claude Code's `agent_pid`. `agents`
lists the connections now: name, `role`, seconds since its last request, the
file it was last at, `agent_pid` and `agent`; a lookout's row also has its
report now (`report`). kiri keeps no record of who changed what.

### `rpc-agent_state`

What an AI agent's session (Claude Code, Antigravity, ...) is doing now, from
the hooks of the kiri plugin:
`{"agent_pid": 123, "agent": "claude", "state": "working", "session_id": "…", "transcript": "…", "cwd": "…", "cell": "…", "role": "lookout"}`
(`claude_pid` in place of `agent_pid` is Claude Code's, as hooks sent it before).
`transcript` is the file of the conversation (Claude Code's `transcript_path`):
the Ghostty grid and the hub's desk, made again, go on only with a
conversation whose file is there. `role` is `KIRI_ROLE`: the lookout's cell
records only a `lookout`'s conversation.
`state` is `working`, `permission` (waiting for the person to allow a tool),
`reply` (waiting for the person's next prompt), or `ended` (forget it). Each
state replaces the one before; kiri keeps no history, and forgets a session
whose agent's process is gone. A bridge that sends the same `agent_pid` in
`hello` gets that state on its row of `agents` (`state`, `state_s` seconds
since it changed, `session_id`, `transcript`, `cwd`, `cell`); a session whose bridge has not
connected yet is a row with `"connection": null`. The status line shows the
sessions waiting for the person as `!2` beside the agents (`'showagents'`,
group `KiriAgentsWaiting`). With `--embed` it does nothing. The answer is
`{"log": …}`: null with `'claudelog'` off, else where to write the
conversation (`dir`) and, for a session with a `cell`, when kiri laid its
grid (`grid`, seconds since the epoch; null with no grid). With `log`, the
path of a log the hook wrote, a buffer of that file with no changes is read
again (one undo step; a cursor on its last line goes to the last line).

### `rpc-report`

A lookout (a connection whose `hello` said `role` `lookout`) replaces its list
of the problems it finds now: `{"items": [{"path": "src/a.rs", "line": 3,
"col": 5, "severity": "error", "text": "…"}]}`. `line` and `col` count from 1,
as compilers print them, and may be left out; so may `path`. `severity` is
`error` (the default), `warning` or `info`. At most 1000 items. The list goes
when the connection does; nothing of it is kept. A change of the list sends
`agents_changed`. A lookout's requests that would change something (`edit`,
`set_lines`, `keys`, `ex`, `save`, `open`, `fog` that brings, clears, joins
or leaves, …) are refused with 403; what reads (`state`, `get_text`,
`search`, `agents`, a bare `fog`, …) and `subscribe` are answered. A lookout
stays a lookout.

### `rpc-note`

A connection puts one line about itself: `{"text": "Editor review ▸ Write
the article"}`. A connection of any role may (a lookout too). Line breaks and
runs of spaces become one space; at most 200 characters. An empty text or
`null` takes it away, and so does the connection going; nothing of it is
kept. It is the `note` of the connection's row of `agents`, and a change sends
`agents_changed`. The status cell (`kiri --status`) shows the notes at its
top. The hub puts there the task (the step now) of the kiri's project (#256).

### `rpc-fog`

The deep fog ([fog.md](fog.md)): `{"enter": true}` brings it, `{}` says
which files changed since (with `path`, that file's diff), `{"clear": true}`
clears it and answers the diff. `{"join": true}` and `{"leave": true}` are for
sessions working as equals: the first to join brings the fog, the last to
leave clears it and gets the diff (`last: true`). A fog brought by `enter`
or `:set deepfog` stays after the last `leave`, for whoever brought it. A
session that ends without leaving drops out, but the fog does not clear even
if it was the last (nobody would get the diff): the status line shows
`[fog 0]`, and the person clears it with `:set nodeepfog`, or the next session
to join carries on with it.

### `rpc-help`

`{"topic": "gc", "lang": "en"}`: the topic's Markdown from this help. Several
matches give their names (`matches`); no topic gives the contents. English
unless `lang` says otherwise (the user's `'helplang'` is not read).

### `rpc-toggles` `rpc-toggle`

The switches of `:Toggles`. `toggles` lists them: `name`, `label`, `kind`
(`option` for an option of `:set`, `command` for a state a command brings,
as `:Fog`), the `command` that turns it, and whether it is `on`.
`{"name": "fog", "on": true}` turns one on (`false` off, no `on` over) as
typing its command does, and answers its state after. A subscriber
(`rpc-subscribe`) hears `toggled` when a switch turns, by a key, a command
or another connection: `changed` names the ones that turned, `toggles` is the
list as it is now.

The answer of `toggles` and `toggled` also carry the `notices`, what is
waiting for the person: each has a `name` (`unsaved` for the buffers with
changes not written, `outside` for the files kiri found changed outside and
has not read again), a `label`, a `count` (the ones at 0 are listed too) and
the Ex `command` that shows them (run it with `rpc-ex`). A count that moves
sends `toggled` too, with its name in `changed`. `outside` reads no disk: it
counts what kiri found when it last looked.

### `rpc-lsp_diagnostics`

The diagnostics the language servers tell now ([lsp.md](lsp.md); only in a build with the feature `lsp`, and with `'lsp'` on: off, 400). With `path`, that file goes to its server (opened in the background if it is not open) and only its diagnostics come; without, those of every file a server told of, open or not. Each has `path`, `line` and `col` (from 0, in characters), `severity` (`error`, `warning`, `info`, `hint`), `message` and `source`. `ready` says whether every server is ready and idle (no `$/progress` work going on) and has sent diagnostics for the latest text of the files given to it. `servers` lists the servers running: `name`, `root`, `ready`, `busy`, `progress`. It answers at once: for the newest results, ask again until `ready`.

### `rpc-lsp_request` `rpc-lsp_result`

`lsp_request` asks the server about `line` and `col` of `path` (from 0, in characters; outside the buffer, 400): `what` is `definition` (the default), `type_definition`, `implementation`, `references` or `hover`. It answers an `id` at once. Given that `id`, `lsp_result` answers `done: false` while the answer has not come, else `done: true` and `locations` (each `path`, `line`, `col` and the line's `text`; for `hover`, the Markdown `hover` instead), and forgets it (the same `id` again is 404). An error of the server is 502. `busy` says whether a server is still getting ready or at work: an empty answer then may change if asked again later.

## The MCP tools

`plugin/kiri_mcp.py` is a bridge between an MCP client (Claude Code) and
kiri: `--socket {path}` joins a `--listen` session, `--embed` starts a kiri of
its own. Without either, it takes the session in `KIRI_SOCKET`, else finds the
session of the working directory, else starts a private kiri and says so with
the first tool's result (the person does not see those edits). It is also a
Claude Code plugin: when its hooks find a shared session, they tell the new
conversation to edit through the kiri tools. Lines are numbered from 1 in the
tools. What takes an agent's time is the number of calls, so one call can
carry many changes and save too (`save`).

### `kiri_read` `kiri_list_buffers`

Read a file (or some of its lines) as it is in the editor, unsaved changes
included; list the open files with their versions, and whether the session is
shared (with its socket) or private.

### `kiri_replace`

Replace pieces of text that each occur once (`edits` for several at once).
The place is found by the text, so lines added above by someone else do not
matter. A change whose text is gone is refused.

### `kiri_substitute`

Replace every match of a Python regular expression; `count` says how many you
expect.

### `kiri_edit` `kiri_insert`

Replace lines saying what they hold (`expect`); insert lines before a line.

### `kiri_write`

Write a whole file: a new one, or one you have read whole and nobody changed
since. Pass in `version` the version you read (from `kiri_read`, or from the
answer of your own last edit); nothing is written if the file is at another
version now.

### `kiri_search` `kiri_save`

Find a regular expression in a file; write a file to disk. A file changed
on disk since kiri read it is not written over, unless `force` (#231).

### `kiri_commit`

Commit to git only the changes this agent made through its bridge. A change
on top of someone else's uncommitted change is refused (`wait_seconds` waits
for their commit). Not offered in the deep fog. A file git ignores and
`HEAD` does not have is left out, and its changes forgotten, as the answer
says (#230; a person adds one with `git add -f`).

To delete whole files, list them in `remove`: they go from git and from
the disk in the same commit (the only way the kiri tools delete a file).
Only a file as `HEAD` has it on disk, with no unsaved change in the
editor, is removed; if someone has changed it, nothing is committed.

On a shared kiri (`--listen`), in a repository with an `origin` remote, the
commit goes on the `HEAD` of the branch checked out, which is pushed, with
one draft pull request for it (#141, #145). On the default branch (`main`,
say), a `kiri/<date>` branch is made from the same commit first and checked
out (no file changes); on any other branch, the commit goes on that branch.
Each agent's commits stay its own, and each adds its part to the
description (`.git/kiri/pr/<branch>.md`: what `body` says, else the message
after its first line; through kiri when the description is open in it,
with the changes to it not saved yet). `HEAD` and the index move with the commit, so what
is committed no longer shows as a change in the working tree. `sync` runs
first: once the pull request is merged, it goes back to the default branch,
and the commit starts a new branch. On a kiri of your own (`--embed`), in a
repository with no remote, or with the bridge's `--commit-head`, it goes on
the `HEAD` of the branch checked out, with no push and no pull request.

A repository can have its own rules for this in `.kiri/git.json` at its top
(#201): `branch` (the name of the branch made on the default branch, with
`{date}` `{time}` `{day}` `{agent}` filled in), `fog_branch` (the same for
the deep fog's `kiri_fog_pr.py start`), `push` (`false`: commit on the
checkout only, on a new `branch` when one is given, with no push and no pull
request) and `pr` (`draft`, and `title`). What it does not give is as above.
The description starts from the repository's
`.github/pull_request_template.md` when it has one. A file not as it should
be stops the commit and says what is wrong. `kiri_fog_pr.py rules` shows
the rules in force (what the file does not give filled in, example names,
the pull request template). The plugin's `setup` skill (`/kiri:setup`)
makes a repository's kiri settings at once: this file, the lookout's
`.kiri/lookout.md` and the `.gitignore` lines (#202). In the same round it
sets up this machine's drawing program for `:Draw` ('drawprg'): it installs
`kiri-draw`, or adds `silent! set drawprg=…` to the kirirc, which is not
committed.

    {"branch": "feature/{date}-{agent}", "push": true, "pr": {"draft": false, "title": "{agent}: {day}"}}

### `kiri_fog`

The deep fog, for whoever runs the agents: `enter`, `status`, `clear`; for
sessions working as equals, `join` and `leave`. The diff of a cleared fog
is in the answer and in a temporary file, whose path the answer gives. With
the fog's pull request (`plugin/kiri_fog_pr.py`: a branch and a draft pull
request made when the fog comes, whose description each member writes their
part of; #123), the answers to `enter` and `join` give the description's
draft file, and the last `leave` tells how to `finish`; without one, `enter`
and a `join` that brought the fog tell how to open it, and `status` and a
`join` into a fog brought otherwise (`:set deepfog`, say) say it has none
yet and how to open it. The fog's pull
request is the fog's, not one task's: whatever is changed through this
editor while the fog lasts goes in, whoever changed it and for whatever
task. An agent that neither brought nor joined the fog is told on its
first edit in it, in one line: the fog is on, it commits nothing and opens
no pull request of its own, and where the draft is when there is one, or
how to open the fog's when there is none (`status` gives the pull request
too). `clear` is refused, naming them,
while another Claude Code session is at work (its hooks say `working`);
`force: true` clears anyway.

### `kiri_agents` `kiri_wait_changes`

Who is connected now; wait until someone changes a file.

### `kiri_help`

This help: a topic by name (`gc`, `:s`, `'deepfog'`, `kiri_fog`) or a word.
English unless `lang` is `ja`.

### `kiri_sketch`

The person's drawings by hand, as pictures (#261). What they draw and save
with `:Draw` (or `kiri-hub draw`) goes in `.kiri/sketch/` of kiri's working
directory. The latest by default; `count` gives up to the 4 latest, `name`
one by its name; the others come as a list of names. Look when the person
says they drew something or points at a sketch: it is part of their
instructions. A picture over 5 MB is not sent: its path is.

### `kiri_lookouts`

What the lookouts of the session find now, lookout by lookout: `file:line:col:
severity: text`, with the file as a full path. With `path`, only what is
about that file. The lists are what each lookout finds now (they replace
the ones before, and go with the lookout), not a history. For the agents:
look before you say you are done or commit, and fix what is about your own
changes. A lookout has it too (to not tell what another already tells).

### `kiri_report`

A lookout's only (a bridge started with `--role lookout`, or `KIRI_ROLE=lookout`):
replace the list of problems the lookout tells of now (`rpc-report`), the
whole list each time. A lookout's bridge offers only the tools that read, and
this one.

### `kiri_diagnostics`

The problems the language servers find now, as `file:line:column: severity: text [source]` (lines and columns from 1), in the text as it is in the editor, unsaved changes included. With `path`, only that file, whose server starts if it is not running. Waits up to `wait_seconds` (20 by default) for the servers to be done with the latest text, and says so when it could not wait that long. In a kiri the bridge started for itself, it turns `'lsp'` on; in a shared kiri where it is off, it fails until the person turns it on (`:lsp enable`). Lookouts have it too.

### `kiri_lsp`

Asks the language server about a name in a file: its definition (`definition`, the default), the definition of its type (`type_definition`), its implementations (`implementation`), every place that uses it (`references`) or its type and documentation (`hover`, in Markdown). The place is the line (`line`, from 1) and the name as written on it (`symbol`; `occurrence` for its 2nd, 3rd ... on the line). The answer lists `file:line:column: the line`. It answers for the text with its unsaved changes, so it is more exact than a text search, for callers for one.

## Lookouts

A lookout is a program that lives in a session with one purpose
(`tools/kiri_lookout.py`). It writes nothing; it tells what it finds with
`report`. The window in the browser (the hub, `hub/`) shows each
lookout's list at its top. Lookouts were called ghosts before #188; `role`
`ghost`, `--role ghost` and `KIRI_ROLE=ghost` still mean a lookout.

- `python3 tools/kiri_lookout.py check`: when editing has been quiet for 5
  seconds (`--quiet`), it brings a git worktree of its own to what the working
  tree is now (uncommitted changes, untracked files) with kiri's unsaved
  buffers on top, and runs `--cmd` there (`cargo check --message-format
  short`). The lines `file:line:col: …` of the output are the problems. It
  touches neither the working tree nor the buffers, and builds into a
  directory of its own. The worktree goes when the lookout ends
- `python3 tools/kiri_lookout.py review`: does what `check` does, and when
  the check passes and 20 lines (`--min-lines`) or more changed since its
  last look, has Claude Code (`claude -p`, sonnet by `--model`) read the
  change and the files around it in the worktree, with Read, Grep and Glob
  only. It finds what a build cannot: callers, tests, the README or the help
  still saying the old thing, a name renamed in one place only. One look may
  spend $1 (`--max-usd`); after $5 (`--budget`) it looks no more. A problem
  it found goes once its file changes
- `python3 tools/kiri_lookout.py watch`: tells of an agent that has sent
  nothing for 2 minutes (`--idle`) in the deep fog, of a fog left with nobody
  in it (`[fog 0]`), and of two or more agents at one file
- `KIRI_ROLE=lookout claude --agent kiri:kiri-lookout`: Claude Code as a lookout
  you can talk to. Its bridge says it is a lookout, so kiri refuses its
  writes; it reads with the kiri tools and tells what it finds with
  `kiri_report`. The lookout's cell of a Ghostty grid (`'ghosttygrid'`)
  starts this one

The agents read what the lookouts find with `kiri_lookouts`. Claude Code
has two commands for it (the plugin's skills). `/kiri:lookout` has a
lookout look: typed in a lookout's session (`kiri:kiri-lookout`), it looks
at the changes now once and tells with `kiri_report` (`/kiri:lookout keep`
keeps watching); typed in another session, a lookout subagent looks and
answers that session (not in `kiri_lookouts`). `/kiri:lookout-check` has the
agent check each finding against the text as it is now, fix the ones about
its own work, and answer with what it fixed, what was not a problem and what
it left for others (give it a file for that file only).

What a lookout looks for can be set for each project in `.kiri/lookout.md`
(from the session's directory): what to look for besides, such as two files
that must say the same, or what not to. `review` puts it in what it asks
Claude Code (read from the disk at each look), and `kiri:kiri-lookout` reads
it before it looks; where it differs from the lookout's own rules, it comes
first. An example is in the plugin's `skills/lookout-notes/example.en.md`. To
add what comes to mind while you work, ask an agent: the plugin's
`lookout-notes` skill adds it (a lookout cannot write, so it answers with the line to add).
Most projects ignore `.kiri/` in git: to share the file, ignore
`/.kiri/*` and add `!/.kiri/lookout.md` (and `!/.kiri/git.json`, for the
rules of `kiri_commit`). The plugin's `setup` skill writes them all.

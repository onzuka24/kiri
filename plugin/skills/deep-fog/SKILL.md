---
name: deep-fog
description: Run several agents on one codebase at once through kiri without coordinating their order, then check and commit everything once. Use when you split a task among subagents (or several claude -p processes) that edit the same files, or when several Claude Code sessions started separately work on one kiri as equals.
---

# The deep fog

In the deep fog, the agents' edits go in without anyone minding the order or each other's half-done work. What holds in every mode still holds: an edit is never lost (a stale edit is refused), one call's edits go in together, and the person can undo. What changes: nobody commits on their own; the result is looked at once, as one diff.

## Steps

1. **Enter**: `kiri_fog` with `action: "enter"`. From now on `kiri_commit` is refused.
2. **Open the pull request** (when the change will be one, on a GitHub repository): `python3 <plugin>/kiri_fog_pr.py start [--branch <name>]`; the `enter` answer gives the full path. It works on the branch checked out: on the default branch it makes one from the same commit (`fog/<date>`, `--branch`, or `fog_branch` of the repository's `.kiri/git.json`) and checks it out, which changes no file; when the repository opens no pull requests (`push: false` there), it says so: commit the fog's diff with git at the end instead; on any other branch, it uses that branch and its pull request (the agents' `kiri_commit`s go there too). It opens a draft pull request if the branch has none, and writes a draft of its description (a file outside the working tree). The pull request is the fog's, not your task's: other sessions on the same editor may work on other tasks while the fog lasts, and their changes go in too. So it starts with a name for the fog (`deep fog <date>`, branch `fog/<date>`), and gets its title when you finish.
3. **Split the work** and start the workers. Subagents: the `kiri:kiri-worker` agent, which has the kiri editing tools only (no `kiri_fog`, no `kiri_commit`). Give each worker its part, the files it may change, the draft's path if there is one, and say that others edit the same files at the same time. Separate `claude -p` processes: start their bridges with `--tools` leaving out `kiri_fog` and `kiri_commit`, and `--name` to tell them apart.
4. **Watch** (optional): `kiri_agents` lists who is connected now and the file each was last at; `kiri_fog` with `action: "status"` lists the files changed so far, with lines added and removed. An agent that disconnected is done. `kiri_lookouts` tells what the session's lookouts (if any) find now: build errors and stale callers or docs, unsaved changes included. `kiri_fog_pr.py note` puts the draft on the pull request so far.
5. **Check** when all are done: build, run the tests. Fix what is broken yourself, or send a worker back.
6. **Clear**: `kiri_fog` with `action: "clear"`. It is refused while another Claude Code session on the editor is at work (it names them): wait until they wait for the person, or pass `force: true` to take their half-done changes in. The answer is the diff of everything since step 1, and the file it is saved in. Read it: changes outside the task, leftovers, two workers doing the same thing. To fix things after it cleared, `enter` again: `finish` takes that fog's diff too, after the first.
7. **Commit** once, describing the whole change: every part, yours or not. With a pull request: write the summary in the draft, then `kiri_fog_pr.py finish --diff <the saved diff> -m "<message>" --title "<title for all of it>"`. It puts the fog's diff on the branch as one commit (from the diff, so what was in the working tree before the fog stays out, as a change), pushes it, moves HEAD and the index to it, and puts the draft on the pull request, which stays a draft for the person to look at. Without one: `git add` only the files in the diff and commit with git.

## The description, written by everyone

The draft is a file like any other in kiri, so everyone writes their own part in it at the same time without losing anyone's: an edit is refused when the text it replaces has changed. Everyone who changed something in the fog (a worker, a member, a session on another task that only edited) adds a part under "Parts" before it is done, with `Closes #N` for an issue it settles: `kiri_replace` on the draft, replacing `<!-- parts end` with `### <your name>\n\n<what you changed, and why>\n\n<!-- parts end`, with `save: true`. Write what the diff does not say: the reason, what you chose not to do, what is left. Keep the others' parts as they are. The draft holds everyone's parts, so `note` and `finish` can put it on the pull request in any order and lose nothing. Never edit the description on GitHub with `gh pr edit --body` in the fog: the last write wins there.

The person at the screen sees the workers' edits in grey and `[fog]` on the status line while the fog lasts, and the diff in a new tab page when it clears.

## A fog you did not bring

The fog is the editor's, not a team's: while it lasts, every change made through this editor is in its diff, whoever made it and for whatever task. Mixing is the fog's way (half-done work and other tasks included; the tests at the end are what check it all). So when you work on this editor and a fog is on (your first edit in it says so, and `kiri_fog` with `status`):

- work as usual, through kiri;
- do not commit, and do not open a pull request of your own, not even one made from a temporary index away from the working tree: your change is the fog's, and goes into its one commit;
- write your part in the fog's draft when it has one (above), before you are done;
- do not clear the fog: whoever brought it does, when nobody is at work any more.

## Sessions as equals

When several sessions were started separately on one kiri (`--listen`) and nobody runs the others, there is nobody to enter and clear the fog. Each session takes part as an equal instead (bridges started with `--fog peer` offer only `join`, `leave` and `status`):

1. **Join** when you start: `kiri_fog` with `action: "join"`. The first session to join brings the fog (the diff starts then); the others join it. The status line shows the number of members: `[fog 3]`.
   - If you brought it, open the pull request (`kiri_fog_pr.py start`, step 2 above; the `join` answer gives the full path), unless the person said not to.
   - If you joined it, the answer gives the pull request and the draft when there is one already. It may come a little after you join: `kiri_fog_pr.py show` tells. When the fog has none (the person brought it with `:set deepfog`, or whoever brought it did not open one), the answer says so: open it, unless the person said not to. If `start` says there is one already, someone opened it in the meantime: `show` tells where.
2. **Work** on your part with the kiri editing tools. Do not commit: `kiri_commit` is refused in the fog, and `git commit` would take the others' half-done work.
3. **Write your part** of the description in the draft (above), if the fog has a pull request.
4. **Leave** when your part is done: `kiri_fog` with `action: "leave"`. If others are still in, that is all: stop.
5. If the answer says you were **the last** (`last: true`), the fog has cleared and the answer is the diff of everything, and the file it is saved in. It is ordinary editing now, and the whole change is yours to finish:
   - save the files in the fog's diff (`kiri_save`), build, run the tests, and fix what fails;
   - with a pull request: write the summary in the draft, then `kiri_fog_pr.py finish --diff <the saved diff> -m "<message>"`. Fixes made after the fog cleared are not in its diff: make them in a fog of your own (`join` again, fix, `leave`) and give its diff after the first (`--diff <first> --diff <second>`);
   - without one: `git add` **only the files in the fog's diff** (other changes in the working tree are not part of it) and commit once, with a message for the whole change;
   - if the tests cannot be made to pass, do not commit: leave the change in the working tree and tell the person what fails.

If the last `leave` says the fog was brought by someone else, it stays for them to clear: do not commit. For the other cases (a session that ends without leaving), `kiri_help` with topic `rpc-fog`.

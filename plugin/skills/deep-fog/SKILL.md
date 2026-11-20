---
name: deep-fog
description: Run several agents on one codebase at once through kiri without coordinating their order, then check and commit everything once. Use when you split a task among subagents (or several claude -p processes) that edit the same files, or when several Claude Code sessions started separately work on one kiri as equals.
---

# The deep fog

In the deep fog, the agents' edits go in without anyone minding the order or each other's half-done work. What holds in every mode still holds: an edit is never lost (a stale edit is refused), one call's edits go in together, and the person can undo. What changes: nobody commits on their own; the result is looked at once, as one diff.

## Steps

1. **Enter**: `kiri_fog` with `action: "enter"`. From now on `kiri_commit` is refused.
2. **Split the work** and start the workers. Subagents: the `kiri:kiri-worker` agent, which has the kiri editing tools only (no `kiri_fog`, no `kiri_commit`). Give each worker its part, the files it may change, and say that others edit the same files at the same time. Separate `claude -p` processes: start their bridges with `--tools` leaving out `kiri_fog` and `kiri_commit`, and `--name` to tell them apart.
3. **Watch** (optional): `kiri_agents` lists who is connected now and the file each was last at; `kiri_fog` with `action: "status"` lists the files changed so far, with lines added and removed. An agent that disconnected is done.
4. **Check** when all are done: build, run the tests. Fix what is broken yourself, or send a worker back.
5. **Clear**: `kiri_fog` with `action: "clear"`. The answer is the diff of everything since step 1. Read it: changes outside the task, leftovers, two workers doing the same thing.
6. **Commit** once, with git, describing the whole change.

The person at the screen sees the workers' edits in grey and `[fog]` on the status line while the fog lasts, and the diff in a new tab page when it clears.

## Sessions as equals

When several sessions were started separately on one kiri (`--listen`) and nobody runs the others, there is nobody to enter and clear the fog. Each session takes part as an equal instead (bridges started with `--fog peer` offer only `join`, `leave` and `status`):

1. **Join** when you start: `kiri_fog` with `action: "join"`. The first session to join brings the fog (the diff starts then); the others join it. The status line shows the number of members: `[fog 3]`.
2. **Work** on your part with the kiri editing tools. Do not commit: `kiri_commit` is refused in the fog, and `git commit` would take the others' half-done work.
3. **Leave** when your part is done: `kiri_fog` with `action: "leave"`. If others are still in, that is all: stop.
4. If the answer says you were **the last** (`last: true`), the fog has cleared and the answer is the diff of everything. It is ordinary editing now, and the whole change is yours to finish:
   - save the files in the fog's diff (`kiri_save`), build, run the tests, and fix what fails;
   - `git add` **only the files in the fog's diff** (other changes in the working tree are not part of it) and commit once, with a message for the whole change;
   - if the tests cannot be made to pass, do not commit: leave the change in the working tree and tell the person what fails.

If the last `leave` says the fog was brought by someone else (`:set deepfog` or `enter`), it stays for them to clear: do not commit. A session that ends without leaving is no longer a member, but the fog does not clear even if it was the last (nobody would get the diff): the status line shows `[fog 0]`, and the person clears it with `:set nodeepfog`, or the next session that joins carries on with it.

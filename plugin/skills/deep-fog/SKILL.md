---
name: deep-fog
description: Run several agents on one codebase at once through kiri without coordinating their order, then check and commit everything once. Use when you split a task among subagents (or several claude -p processes) that edit the same files.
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

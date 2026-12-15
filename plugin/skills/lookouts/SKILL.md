---
name: lookouts
description: Go through what the session's lookouts have found (kiri_lookouts), check each finding against the text as it is now, fix the real ones that are about this session's work, and report what was fixed, what was not a problem and what is left for someone else. Use when the person types /kiri:lookouts, or asks you to look at or deal with the lookout's findings.
argument-hint: "[file]"
---

# Going through the lookouts' findings

The lookouts (`kiri:kiri-lookout`, `kiri_lookout.py check` / `review` / `watch`) watch the shared kiri and report what does not fit together; they change nothing. This is the round the person would otherwise ask for in words ("check what the lookout found"). If arguments were given (`$ARGUMENTS`), they name a file: look only at that file.

## 1. Read the findings

Call `kiri_lookouts` (with `path` when a file was named). If no lookout is in the session, or none has reported anything, say so in one line and stop. A lookout looks only when asked (on the hub's desk, the buttons above its panel; in a Ghostty grid, its input line), and a list is what it found at its last look, not a history.

## 2. Check each finding against the text now

Read the place with `kiri_read` (unsaved changes included), and the other side when a finding says two things disagree (a caller, a test, the README, the help, a twin file the project's `.kiri/lookout.md` names). Put each finding in one of these:

- **Real, and about this session's work**: fix it (3).
- **Already fixed**: the text no longer says it. A lookout keeps a finding until it looks again, so this is common right after a fix.
- **Not a problem**: say why in one line (the lookout misread the code, or the project decided it this way).
- **Real, but someone else's**: another agent's half-done work, or the person's. Do not touch it; name it in the report so the person can pass it on. In a deep fog, others' unfinished edits showing up is normal.
- **Real, but bigger than a fix**: a design question, or a change outside what this session is doing. Say so and suggest an issue instead of fixing it.

## 3. Fix

Through the kiri tools, as few calls as you can, with `save: true` on the last edit of each file. Run the checks the repository asks for on what you touched (its `CLAUDE.md` or `README`), not the whole suite unless the fix calls for it.

Commit the fixes the way this session commits its work: `kiri_commit` on a shared kiri (only your own changes go in), with the repository's rules for the message. If nothing in this session or the repository says to commit as you go, ask before you commit.

Calling `kiri_lookouts` again right after will still show the old findings: only a new look by the lookout clears them. Do not ask the lookout to look again yourself; tell the person they can.

## 4. Report

In the person's language, short:

- what you fixed (file and line, one line each), and the commit if you made one;
- what was already fixed or not a problem, and why;
- what you left, and for whom.

A finding that comes back though it is not a problem is worth a line in the project's `.kiri/lookout.md` (the `lookout` skill says how). Suggest the line; write it only when the person agrees.

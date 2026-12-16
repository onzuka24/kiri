---
name: lookout-notes
description: Add to or change a project's `.kiri/lookout.md`, the notes that tell kiri's lookouts what else to look for and what to leave alone. Use when the person asks you to have the lookout watch something, or to stop it reporting something, or to write a rule for the lookout, or types /kiri:lookout-notes.
---

# The lookout's notes (`.kiri/lookout.md`)

A kiri session's lookouts (`kiri:kiri-lookout`, `kiri_lookout.py review`) read `.kiri/lookout.md` (from the session's directory) before every look. It adds to what they always look at (callers, tests, the README and docs still saying the old thing, a pair changed on one side only), or takes away from it. Samples: [example.ja.md](example.ja.md), [example.en.md](example.en.md).

## When to write

- When the person asks: "have the lookout check X too", "the lookout need not report Y", "add that to the lookout's notes".
- When you notice something yourself (a twin you had to fix by hand that no build would have caught, a report of the lookout that was not a problem), tell the person and suggest the line. Write it only once they agree: the file is the project's, shared through git.

## How

- Read it first with `kiri_read` (empty: there is none yet). For a new file, the directory must exist (kiri does not make directories: `mkdir -p .kiri`, or ask the person when you cannot run commands), then write it with `kiri_write`, from the sample's headings and comment, without its example lines. Write in the language the file is in, or the person's.
- One item, one line, under the heading it fits (pairs to change together, the project's rules, what to leave alone): what to compare with what, by path (globs are fine), and when it matters. Add why in a few words when it is not plain.
- Only what stays true for the project, not what only today's task needs. Nothing a build, a test, a linter or a formatter already checks, and nothing the lookout always looks at.
- Fold it into a line that says nearly the same rather than adding another. Take away lines that no longer hold (a file gone, a rule dropped).
- Keep it short: every look reads all of it. A few dozen lines at most.
- Save it (`save: true`): `review` reads the disk; `kiri:kiri-lookout` reads it again when it changes.
- To share it, git must not ignore it: if `.gitignore` ignores `.kiri/`, it needs `/.kiri/*`, `!/.kiri/lookout.md` and `!/.kiri/git.json` instead (the `setup` skill sets all of a repository's kiri settings up at once). Tell the person rather than change `.gitignore` unasked. It is committed like your other changes (`kiri_commit`, or the fog's one commit in a deep fog).

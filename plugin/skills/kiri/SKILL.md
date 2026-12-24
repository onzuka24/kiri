---
name: kiri
description: How to edit files through the kiri tools (kiri_read, kiri_replace, ...; mcp__plugin_kiri_kiri__* in Claude Code) with few round trips and without clobbering anyone else's work. Use whenever you read or change files with kiri, or share a kiri session with a person or other agents.
---

# Editing through kiri

kiri is an editor that agents and a person can use at the same time. Your edits land in the editor first; the disk changes when you save.

## Few calls

Each tool call costs you seconds, the editor microseconds. So:

- Make all the changes of a file in **one** `kiri_replace` call, with `edits` (a list of `{old_text, new_text}`). All go in, or none.
- The same change in many places (a rename, a pattern): `kiri_substitute` with a regular expression (Python's `re`), and `count` when you know how many matches to expect.
- Save in the same call: `save: true` on any editing tool. Builds and tests read the disk.
- Read a file once, whole, rather than in pieces.
- A new file, or a whole file only you are editing: `kiri_write`, with `version` set to the version you read it at (`kiri_read` shows it, and so does the answer of your own last edit).

## Place by content, not by line number

`kiri_replace` finds `old_text` in the file as it is now, so it works even when someone added lines above. `old_text` must occur exactly once: add a neighbouring line to make it unique. `kiri_edit` and `kiri_insert` go by line number (from 1) and break when lines move.

## When an edit is refused

Someone changed that text after you read it. Nothing of your call went in. The answer shows what is there now: read it, decide again, and resend. Never "fix" what another agent is in the middle of.

## Sharing a session

- `kiri_list_buffers`: the files open, and the one on the person's screen.
- `kiri_wait_changes`: wait until someone changes a file (a shared session only).
- `kiri_help`: kiri's own help, for details these notes leave out: a key (`gc`), an Ex command (`:s`), an option (`'deepfog'`), a tool (`kiri_fog`).
- `kiri_diagnostics` and `kiri_lsp` (a kiri built with its lsp feature, language servers on): the compiler's view of the text as it is now, unsaved edits included. `kiri_diagnostics` after your edits is faster than a build to see what broke; `kiri_lsp` finds a name's definition or every caller by the language, not by text.
- `kiri_sketch`: what the person drew by hand (`:Draw`, saved in `.kiri/sketch/`), as a picture. When they say they drew something, look: the drawing is part of their instructions.
- `kiri_lookouts`: what the session's lookouts find now (read-only watchers: a build of the unsaved changes, callers or docs left stale). Look before you say you are done or commit, with `path` for your files, and fix what is about your own changes.
- `kiri_commit`: commit only your own changes to git. Each agent's changes are told apart by its bridge, so this needs each agent to run as its own Claude Code process (`claude -p`). Subagents inside one Claude Code share one bridge: for a team of them, use the deep fog instead (the `deep-fog` skill). On a shared editor it commits on the branch checked out (on the default branch, it makes a `kiri/<date>` branch from the same commit and checks it out first), moves HEAD and the index with it, pushes it, and adds your part to that branch's draft pull request: give your part in `body`. The repository's own rules come first: write the commit message as its CLAUDE.md or CONTRIBUTING.md says. Its branch names go in `.kiri/git.json` (the branch's name, whether kiri_commit pushes and opens a pull request at all, the pull request's title and whether it is a draft), and the description starts from its `.github/pull_request_template.md`. What kiri keeps whatever the rules: you commit with kiri_commit, never by hand, and you do not make or switch branches yourself (next item). To delete a file, give it in `remove` (it goes from git and from the disk in your commit; not `git rm`). This is the way to commit when you share kiri: never build a commit by hand (`git commit`, or a temporary index from the working tree), as nothing then tells your changes from the others'.
- **Branches are the person's** on a shared editor: do not move the working tree yourself (`git switch`, `git checkout <branch>`, `git stash`, `git reset --hard`, `git pull` onto changes). The person and other agents see the same files, other agents' uncommitted work is in them, and kiri's buffers keep the old text. The branch checked out is where kiri_commit commits; on the default branch it makes one. When the repository's rules want a branch or a pull request of its own for your task (one per issue, a name with the issue's number) and the branch checked out is another task's, tell the person and let them decide: they make the branch, or ask you to. Only when asked, and only when `git status` shows nobody's work left, switch; then read your files again before you edit them.
- **Programs that write files** (a formatter, a code generator, `cargo update`, `git checkout`): do not run them on files kiri has open. kiri reads what they wrote back as someone else's change, so kiri_commit refuses your changes on those lines; and a buffer kiri has not read back yet is not saved over the disk's new text (the save says so). Check with a program (`prettier --check`), or take its output and put it in with `kiri_write` (`prettier --stdin-filepath f < f`). A program that has to write the disk itself is the person's to run, or to agree to.
- **When kiri_commit refuses**: do what its answer says (wait, `paths`, tell the person). Never commit with `git commit` instead, and never note that as a way around it for next time: tell the person why it refused, and decide with them.
- **A deep fog someone else brought** (your first edit in it says so; `kiri_fog` with `status` too): work in it as usual. Everyone's changes go into its one commit, whatever their task: mixing is the fog's way. Do not commit, and do not open a pull request of your own (not even from a temporary index, away from the working tree). If it has a pull request, write your part in its draft before you are done, with `Closes #N` for an issue it settles (the `deep-fog` skill). Do not clear it: whoever brought it does.

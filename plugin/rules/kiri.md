---
trigger: always_on
description: Read and change files through the kiri tools when a kiri editor is shared
---

# Files through kiri

When the kiri tools are there (the MCP server `kiri`), read and change files with them, not with your own file tools: a person and other agents may be editing the same files in that kiri, and the kiri tools see their unsaved changes and never clobber them.

- Read with `kiri_read`. Make all the changes of a file in one `kiri_replace` call (`edits`), or `kiri_substitute` for the same change in many places, and pass `save: true` with the last one when the disk should change (builds and tests read the disk).
- An edit refused because the text changed: someone else changed it. Read it again and redo yours; never undo theirs.
- Do not change those files with the shell (a formatter, a generator): kiri sees it as someone else's change. Put a program's result in with `kiri_write`.
- Commit with `kiri_commit` only. When it refuses, do what its answer says or tell the person; never commit with `git` instead.
- Do not make or switch branches yourself (`git switch`, `git checkout <branch>`, `git stash`): the person and other agents work in the same working tree. When the repository's rules want a branch of its own for your task, ask the person.
- `kiri_help` tells more (`kiri_help` with `topic: "kiri_replace"`, for one).

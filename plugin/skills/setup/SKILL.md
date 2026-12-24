---
name: setup
description: Set kiri up for a repository in one go (#202): `.kiri/git.json` (the repository's branch and pull request rules, which kiri_commit and the deep fog's pull request follow), `.kiri/lookout.md` (what kiri's lookouts look at) and the `.gitignore` lines that share them, and on this machine the drawing program `:Draw` starts (`'drawprg'`, #261). Use when the person asks to set kiri up for a project, to write its kiri settings, or types /kiri:setup.
---

# Setting kiri up for a repository

A repository keeps its kiri settings in `.kiri/`, committed for everyone who works on it:

- `.kiri/git.json`: its rules for branches and pull requests (#201). kiri_commit and `kiri_fog_pr.py start` read it from the disk each time; what it does not give is kiri's own (`kiri/<date>` branches, pushed, with a draft pull request).
- `.kiri/lookout.md`: what its lookouts look at besides what they always do, and what they leave alone (#188; the `lookout-notes` skill says how to write it).
- `.gitignore`: the two above are shared; the rest of `.kiri/` is the machine's own (`.kiri/claude/`, the conversations written out; `.kiri/chat/`; `.kiri/memo/`, the hub's memos; `.kiri/sketch/`, the drawings).

One more thing is not the repository's but this machine's, and is set up in the same round: the drawing program `:Draw` starts (`'drawprg'`, #261; by default `kiri-draw`, a macOS app built from kiri's repository). It goes in the person's kirirc, not in `.kiri/`, and is not committed.

Make all of it from what the repository and the machine have already, show it to the person at once, and write it only when they say yes.

## 1. Read (change nothing yet)

- Its rules in words: `CLAUDE.md`, `AGENTS.md`, `CONTRIBUTING.md`, `README.md` (branch names, commit messages, pull requests, who may push).
- How it names branches: `git branch -r --sort=-committerdate | head -30`, and the merges (`git log --merges --oneline -20`).
- How it writes commits: `git log --oneline -20`.
- Its pull request template (`.github/pull_request_template.md`): kiri starts the description from it already; nothing to set.
- Whether it has a remote (`git remote -v`): with none, kiri_commit only commits on HEAD, and `.kiri/git.json` matters little.
- What is there already: `.gitignore`, `.kiri/git.json` and `.kiri/lookout.md` (`kiri_read`; empty: none yet), and what kiri goes by now: `python3 <plugin>/kiri_fog_pr.py rules`. `<plugin>` is the kiri plugin's directory, two directories up from this skill's own (this file is `<plugin>/skills/setup/SKILL.md`).
- The drawing program: the person's kirirc (`$XDG_CONFIG_HOME/kiri/kirirc`, else `~/.config/kiri/kirirc`) and a `drawprg` line in it (none: `kiri-draw`); whether its first word is a program on PATH (`command -v`); whether this is macOS (`uname`) with `swiftc` (`command -v swiftc`); and whether kiri's repository is at hand (`<plugin>/../draw/build.sh`, when the plugin comes from a kiri checkout).

## 2. Draft the three

**`.kiri/git.json`**: only what differs from kiri's own. Keys: `branch` and `fog_branch` (the branch made on the default branch, by kiri_commit and by the deep fog's `start`; `{date}` 20261203, `{time}` 100103, `{day}` 2026-12-03 and `{agent}`, the bridge's name, are filled in), `push` (`false`: kiri_commit commits on the branch checked out and pushes nothing, on a new `branch` when one is given and it is on the default branch; the deep fog opens no pull request), `pr` (`draft`, `title`).

- `branch` from the names the repository uses: `feature/…` → `"feature/{date}-{agent}"`; `<user>/<topic>` → keep the form with what kiri knows (`"kiri/{agent}-{date}"`). When the names carry an issue number or a topic, kiri cannot know it: say so, and that on a shared kiri the agents do not make or switch branches themselves (others' work is in the same working tree): the person makes such a branch before the work, or asks an agent to, and kiri_commit then commits on it.
- `push: false` when the repository's rules keep agents (or anyone) from pushing or opening pull requests, or when its pull requests are opened another way.
- `pr.draft: false` only when the repository says pull requests open ready; `pr.title` only when it has a form for them that holds for any change.
- Commit message rules have no key: the agents follow the repository's words. Note them for the person if they are not written down where agents read (CLAUDE.md).

**`.kiri/lookout.md`**: as the `lookout-notes` skill says, from its sample's headings (`<plugin>/skills/lookout-notes/example.en.md`, or `example.ja.md`, in the language the repository writes in): pairs to change together, the project's rules no tool checks, what to leave alone. Only what you can point to in the repository (paths, a rule written in its docs), a few lines each; none rather than guesses.

**`.gitignore`**: these lines, so that only the two are shared:

```
/.kiri/*
!/.kiri/lookout.md
!/.kiri/git.json
```

If it ignores `.kiri/` as a whole now, these replace that line; if it has some of them, add the rest.

**The drawing program** (this machine's): one of these, from what you found.

- It works already (the program is on PATH): nothing to do; say which it is.
- `kiri-draw`, not on PATH, on macOS with `swiftc` and kiri's repository at hand: build and install it with `<plugin>/../draw/build.sh --install` (next to the `kiri` on PATH, where `'drawprg'` finds it). Nothing goes in the kirirc.
- Another drawing program the person names, or no macOS: a line for the kirirc, `silent! set drawprg=<program and its options>` (a space in the value is `\ `, as in `openprg=qlmanage\ -p`; `silent!` lets Neovim read the same file). kiri adds the sketch directory, `.kiri/sketch/`, as the last argument, and the program must save its pictures there: that is where `kiri_sketch` finds the latest for the AI. Say so if the program cannot.
- Neither (no macOS, no program): leave it, and say that `:Draw` will tell the program is missing.

What is there already stays: propose what to add and what to take away (a branch form no longer used, a lookout line about a file gone) as a change, and never drop a line unasked.

## 3. Show it, at once

Show the person the three as they would be written (or the change to each), each with where in the repository it comes from, and what you would do for the drawing program (the command to run, or the kirirc line), and what kiri_commit will then do (`kiri_fog_pr.py rules` prints an example after writing; say it in words now: "on main, kiri_commit makes `feature/20261203-agent-1`, pushes it, opens a pull request ready for review"). Ask before writing; they may change any of it.

## 4. Write and check

- `.kiri/` must exist: kiri does not make directories (`mkdir -p .kiri`; if you cannot run commands, ask the person).
- Write each with the kiri tools and `save: true` (`kiri_write` for a new file, `kiri_replace` for a change).
- Check: `python3 <plugin>/kiri_fog_pr.py rules` exits 0, and its example names look like the repository's. If it says what is wrong, fix that.
- The drawing program: run `build.sh --install` and check that `command -v kiri-draw` finds it, or add the line to the kirirc with the kiri tools and `save: true` (`kiri_write` when there is no kirirc yet; its directory must exist). A kirirc already read takes the line at the next start of kiri, or with `:source` of it. Do not run `:Draw` to try it: it opens a window on the person's screen; tell them they can.
- Commit the three as the repository's rules say (kiri_commit, or the deep fog's one commit), or leave it to the person when they want to look first.

Nothing secret goes in these files: they are shared. The kirirc is the person's own and is never committed here.

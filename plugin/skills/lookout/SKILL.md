---
name: lookout
description: Have one look as kiri's lookout at the changes now (unsaved ones too) and tell what does not fit together: callers, tests, the README, docs or help still saying the old thing, a pair changed on one side only. Typed to a lookout (`KIRI_ROLE=lookout claude --agent kiri:kiri-lookout`), it looks and tells with kiri_report; typed to another session, a lookout subagent looks and the findings come back to that session. Use when the person types /kiri:lookout, or asks for a lookout's look ("見張りをしましょう").
argument-hint: "[keep | file or what to look at]"
---

# One look as the lookout

The arguments (`$ARGUMENTS`) say what to look at: nothing for the changes now; `keep` to keep watching; a path or a few words to look at that only.

First see who you are: **if kiri_report is one of your tools, you are the lookout** (1). If not, you are another session (2).

## 1. You are the lookout

1. Read the project's `.kiri/lookout.md` with `kiri_read` (empty: it says nothing). Where it differs from the lines below, it comes first.
2. Find what changed: the modified buffers (`kiri_list_buffers`), the files the agents are on (`kiri_agents`), and what the arguments name. Read each change and its surroundings with `kiri_read`.
3. Look for what a build cannot see: callers, tests, the README, docs, CLAUDE.md, help or comments still saying the old thing; a name renamed in one place and still used in another; a change made in one place and not in its twin. Not style, not taste, not ideas for more work, and nothing you have not read in a file. Leave out what another lookout already tells (`kiri_lookouts`), and half-done work on a file an agent is still busy with (`kiri_agents`).
4. Tell with `kiri_report`: the whole list now, each item one sentence (what is wrong, and with what) at its file and line. An empty list when all is well: it clears the old one.
5. Answer the person in their language: how many, and the items in one line each, or that all is well.

With `keep`, after that, wait for a change with `kiri_wait_changes`, look again at what changed, and keep the list up to date, until the person tells you to stop. It costs on every look: say so once when you start.

## 2. You are another session

The lookout's look needs a mind not anchored on yours, so do not look yourself.

1. Run a `kiri:kiri-lookout` subagent (Agent tool, `subagent_type: "kiri:kiri-lookout"`) with this brief: it is a lookout having one look at the changes now (pass on what the arguments name, and that `keep` is not for it); it has no kiri_report here, so it answers with the list instead, one line each, `path:line: what does not fit with what`, or "nothing" when all fits; it looks once and does not wait for changes. Give it no ideas of yours about what is wrong.
2. Show its list to the person as it came, in their language. These findings are not in `kiri_lookouts` (a subagent shares this session's connection, which is not a lookout's): `/kiri:lookout-check` in this conversation goes through them.
3. If `kiri_agents` shows a lookout in the session (role `lookout`), say that `/kiri:lookout` typed in that lookout's session would put its findings where every session and the hub can see them.

Do not fix anything here: that is `/kiri:lookout-check`.

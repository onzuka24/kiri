# Comparison 5: three agents, one change

What does it cost to have several AI agents work on one change at the same
time, and does the result hold together? This compares the way that is common
today — each agent in a git worktree of its own, merged afterwards — with
kiri, where the agents share one editor session and one working tree.

The script is [`tools/parallel_compare.py`](../parallel_compare.py). It runs
real Claude Code agents (`claude -p`), so it costs money.

## The task

[`fixture/`](fixture) is a small to-do list program (Python, standard library
only: 170 lines, and 230 of tests). Six features are to be added, each with
a spec and a test file of its own. The three agents get two each:

| Agent | Features |
|---|---|
| `due-recurring` | due dates ([`due.md`](fixture/specs/due.md)), repeating tasks ([`recurring.md`](fixture/specs/recurring.md)) |
| `tags-notes` | tags ([`tags.md`](fixture/specs/tags.md)), notes ([`notes.md`](fixture/specs/notes.md)) |
| `priority-search` | priorities ([`priority.md`](fixture/specs/priority.md)), search ([`search.md`](fixture/specs/search.md)) |

They are separate features, as one would hand to separate people, but they
meet in the same places: the dataclass of a task and its JSON, the options
of `add` and `list`, the line `list` prints, the table of commands in the
README, and the "Unreleased" section of the CHANGELOG. Two also depend on a
feature of another agent: a repeating task, once done, comes back with the
same tags and priority, and search looks in the notes too. Each spec says how
the parts fit together (for instance the whole line of a task), so a right
answer is well defined.

## The arms

| Arm | Agents | Kept apart by | Put together by |
|---|---|---|---|
| `one` | 1 does all six | — | — |
| `worktree` | 3, two features each | a git worktree and a branch each | `git merge`, one branch after the other; an agent resolves each merge that stops with conflicts |
| `kiri` | 3, two features each | nothing: one kiri session, in deep fog | the fog's diff, when all are done |
| `shared` | 3, two features each | nothing: one directory, Claude Code's own tools | — |

Every agent can read with Glob and Grep and run the tests of its features
(`python3 -m unittest tests.test_<feature> ... tests.test_core`). In `one`,
`worktree` and `shared` it edits with Claude Code's own Read, Edit and Write;
in `kiri` with kiri's tools.

Then, in every arm: if `python3 -m unittest` fails on the result, one more
agent is asked to make it pass. Its cost is part of the run: it is what it
takes to put the parts together.

## What is measured

- the wall time and the cost of each phase (work, merge, fix) and in all
- the merge conflicts (files and hunks) in `worktree`, and the edits kiri
  refused because someone else had changed the text (409) in `kiri`
- whether the tests passed before the fix
- whether the result is right, by a check the agents do not see
  ([`check.py`](check.py)): the six features used together, an older file,
  the JSON of a task with everything, the README and the CHANGELOG, no
  conflict markers left, and the given tests unchanged

## Running it

    cargo build --release
    python3 tools/parallel_compare.py --selfcheck /tmp/p5        # no agents, no cost
    python3 tools/parallel_compare.py target/release/kiri results/ --reps 3 --model sonnet

`--only worktree` runs one arm. The runs are interleaved, so that the time of
day does not favour one arm, and a run that is already in
`results/results.jsonl` is skipped. Each run keeps its repository and the
transcript of every agent in its own directory.

[`solution/`](solution) is a right answer, used only by `--selfcheck`.

## First runs: the task is too small

One run of each arm, on 2026-12-01 (Claude Code 2.1.326). Every result
passed the hidden check.

| Arm | Wall time | Cost | Notes |
|---|---|---|---|
| `one` | 67 s | $0.24 | 12 turns |
| `worktree` | 172 s (work 58 s, merge 113 s) | $0.96 | two of the three merges stopped; 20 conflict hunks in all four files |
| `kiri` | 59 s | $0.61 | 2 edits refused (409) |
| `shared` | 83 s | $0.69 | |

Sonnet, six features. An earlier try with three features on Haiku came out the
same way: `one` 55 s, `worktree` 122 s (83 s of it merging), `kiri` and `shared`
62 s.

What these say:

- If the work is split among three agents, sharing one working tree (`kiri`,
  `shared`) took a third of the time of worktrees and cost a third less. The
  difference is the merge: two thirds of the `worktree` run.
- At this size, splitting does not pay at all: one agent rewrites the whole
  program in a dozen turns, as fast as three and for 40% of the cost.
  Comparisons 3 and 4 of `tools/agent_compare.py` found the same.
- `shared` is close to `kiri`: Claude Code's Edit already refuses to write a
  file that changed since it was read. With one run each, there is no telling
  them apart yet.

So the comparison needs a task that is too big for one agent to do quickly:
see "Next" below.

## Related work

What we found on 2026-12-01, read from the papers' pages. Most are 2026
preprints; check the numbers against the papers before quoting them.

- **STORM** — Liu et al., "Multi-agent Collaboration with State Management",
  arXiv [2605.20563](https://arxiv.org/abs/2605.20563) (May 2026). Engineers
  share one workspace. A write is refused when a file the agent read has
  changed since, and the agent gets the current content and a diff. This is
  kiri's `expect` / 409 at the level of whole files. Compared with a
  single agent and with worktrees merged afterwards (`GitWorktree`), on
  Commit0-Lite and PaperBench (Sonnet 4.6, Qwen, DeepSeek). Commit0-Lite
  macro score: STORM 82.5, GitWorktree 63.8, single agent 66.4. The authors
  name as limitations that edits to different functions of one file are
  refused too (file granularity), and that writes from the shell are not
  seen. The merge is not measured on its own.
- **AgentRoom** — Cho and Lee, "AgentRoom: Concurrent Multi-Agent Coding in a
  CRDT-Backed Shared Workspace", arXiv
  [2608.23740](https://arxiv.org/abs/2608.23740) (NeurIPS 2026). A
  CRDT-merged shared file system, and MCP tools to claim files and broadcast.
  Agents run in Claude Code, Codex CLI and Gemini CLI. Compared with one
  agent, with separate workspaces united file by file afterwards (not a git
  merge), and with a ChatDev-like pipeline. AgentRoom scored higher and
  abandoned fewer hard tasks. Quality fell beyond two agents. The authors
  find that the coordination tools carry most of the gain, more than the
  shared workspace itself.
- **CAID** — Geng and Neubig, "Effective Strategies for Asynchronous Software
  Engineering Agents", arXiv [2603.21489](https://arxiv.org/abs/2603.21489)
  (CMU, 2026). A manager hands parts to engineers, each in a git worktree,
  and merges their commits. A shared workspace where agents are only told
  not to overlap (with no check on writes) did worse than worktrees.
  Against one agent, multi-agent cost 2 to 4 times as much and saved little
  wall time (Commit0-Lite, Sonnet 4.5: 53.1 in 693 s for one agent, 59.1 in
  1583 s for four engineers).
- **ParallACT** — Mediratta, Xiao et al., "Decentralized Multi-Agent
  Coordination and Communication in Shared Codebases", arXiv
  [2611.00314](https://arxiv.org/abs/2611.00314) (UT Austin, 2026). Two
  agents with separate requirements, combined afterwards. On requirements
  that contradict each other, Claude Code with Opus fell from 62% (one agent
  given both) to 16%. 58% of those failures were integration failures: each
  patch passes alone, the two together do not. 98% of those gave a git merge
  conflict.
- **NP-Bench** — Muku, "Verifying Coordination in Parallel Coding Agents",
  arXiv [2610.07261](https://arxiv.org/abs/2610.07261) (2026). Agents in
  worktrees with a real merge. A planner that gives each agent its own files
  beforehand brought merge conflicts from 13 to 0.
- **CodeCRDT** — Pugachev, arXiv
  [2510.18893](https://arxiv.org/abs/2510.18893) (2025). One shared Yjs
  document. Compares its own sequential and parallel modes only: parallel
  was 21% faster on some tasks and 39% slower on others.
- On one agent against several in general, most reports agree: 2 to 5 times
  the cost, and an uncertain gain in time (for example
  [ECER 2026](https://ecer.eraa.at/archive/ecer-2026/papers/When_Do_Multi-Agent_LLM_Systems_Outperform_Single-Agent_Approaches_An_Empirical_Comparison_Across_Different_Task_Types.pdf)).

So "a shared workspace beats worktrees merged afterwards" has been claimed
before (STORM, AgentRoom). What none of these papers does, and what this
comparison can add:

1. **The merge measured on its own**: its time and cost, as a phase of the run.
2. **Refusal at the level of the text, not the file**: kiri's `expect` refuses
   an edit only when the text it replaces has changed. `shared` here (Claude
   Code's Edit) refuses at the level of the file, like STORM.
3. **A person in the session**: in none of the papers does a person watch or
   step in while the agents work. In kiri, the person sees unsaved edits as
   they are made, types into the same buffers, and can undo an agent's
   change. That is shown by a demo rather than measured.

## Next

The main measurement will use a part of **Commit0-Lite** (implement Python
libraries against their test suites), as CAID and STORM do. A run takes one
agent tens of minutes, the numbers sit next to published ones, it needs only
Python to reproduce, and it is not a task we wrote ourselves. The to-do list
here stays as the quick version.

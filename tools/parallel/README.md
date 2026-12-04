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
see "Commit0-Lite" below.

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

Products, read on 2026-12-04 from their own pages (they change fast, so quote
them with the date):

- **Zed's Parallel Agents** ([docs](https://zed.dev/docs/ai/parallel-agents),
  [blog post of 2026-04-22](https://zed.dev/blog/parallel-agents), shipped in
  v0.233.5 per [issue #51426](https://github.com/zed-industries/zed/issues/51426)).
  Several agent threads run at once in one window. A worktree is chosen per
  thread, and the docs advise: "If two threads might edit the same files,
  start one in a new Git worktree". Nothing is documented that detects or
  refuses edits that meet in one file. The person follows the agent and
  accepts or rejects its changes hunk by hunk ([agent
  panel](https://zed.dev/docs/ai/agent-panel)). Changes are merged "through
  your normal Git workflow", with no commit per agent.
- **Agent Client Protocol** (ACP, started by Zed: how an editor runs an outside
  agent such as Claude Code or Codex CLI).
  [`fs/read_text_file`](https://agentclientprotocol.com/protocol/file-system)
  reads the editor's text "including unsaved changes", the same idea as
  kiri's text living in the editor. `fs/write_text_file` writes the whole
  file with no version or expected content, and there is no method to replace
  a range. Several agents on one file are not mentioned.
- **GitButler's virtual branches with Claude Code hooks**
  ([blog, 2025](https://blog.gitbutler.com/parallel-claude-code)). One working
  directory holds the changes of several branches. A hook passes the Claude
  Code session id, and GitButler makes a branch per session and puts that
  session's work on it, one commit per chat round (the message is the prompt,
  rewritten by AI later). Push and pull requests are left to the person. The
  post does not say whether changes are split by file or by hunk, or what
  happens when two sessions edit one file, and nothing guards the writes.
  [Trigger.dev](https://trigger.dev/blog/parallel-agents-gitbutler)
  (2026-04-16) quotes the GitButler team that "overlapping areas can
  definitely lead to problems", advises worktrees or sequential work for
  overlapping work, and replaced the hooks ("one session to one branch") with
  a skill that has the agent run `but commit <branch> --changes <files>`.
  GitButler's documentation page on the hooks gave 404 on 2026-12-04.

Mechanism by mechanism:

| kiri | Similar | Difference |
|---|---|---|
| Replace by content (`kiri_replace`) | `str_replace` of Anthropic's text editor tool, Claude Code's Edit | Refused only when the replaced text changed (Edit refuses when the file changed since it was read) |
| Versioned writes (`if_version`) and 409 | HTTP ETag and `If-Match`, LSP's versioned document edits | The same optimistic concurrency |
| The editor as a server for outside programs (`--listen`, `--embed`) | Neovim's msgpack-RPC (same flags), Emacs server | Nearly Neovim's shape |
| Agents read unsaved text | ACP's `fs/read_text_file` | ACP writes whole files unchecked |
| A person and agents see and edit one buffer | Google Docs (OT), Zed's collaboration and agent following | Zed advises a worktree when files may overlap |
| The person's undo takes back everyone's changes in time order | — | Collaborative editors usually undo only your own changes (Yjs's UndoManager picks by origin). kiri chose the opposite on purpose |
| Commits per agent from one working tree (`kiri_commit`) | GitButler's virtual branches and hooks, Jujutsu's `split` / `absorb` | GitButler ties a session to a branch and does not guard overlaps in one file. kiri splits by the hunks each bridge sent, and the writes are guarded by range |
| Mix in any order, test once at the end (deep fog) | Trunk-based development | Integration happens at edit time, not at commit time |

So "a shared workspace beats worktrees merged afterwards" has been claimed
before (STORM, AgentRoom), and each mechanism above has a precedent. What none
of these papers and products does, and what this comparison can add:

1. **The merge measured on its own**: its time and cost, as a phase of the run.
2. **Refusal at the level of the text, not the file**: kiri's `expect` refuses
   an edit only when the text it replaces has changed. `shared` here (Claude
   Code's Edit) refuses at the level of the file, like STORM. ACP's write does
   not check, and Zed advises a worktree instead.
3. **A person in the session**: in none of the papers does a person watch or
   step in while the agents work. In kiri, the person sees unsaved edits as
   they are made, types into the same buffers, and can undo an agent's
   change. That is shown by a demo rather than measured. (Zed lets the person
   follow an agent and review its hunks, but its docs send threads that may
   meet in one file to separate worktrees.)
4. **Commits per agent when they edit the same file**: GitButler makes one
   branch per session in a shared directory but does not guard overlaps;
   `kiri_commit` commits only the hunks that agent sent and refuses the ones
   that sit on another agent's uncommitted change.

## Commit0-Lite: work big enough to split

[`tools/commit0_compare.py`](../commit0_compare.py) runs the same four arms on
libraries of **Commit0-Lite**, as CAID and STORM do: each library has the
bodies of its functions replaced by `pass`, and the score is the share of the
tests that pass on the original that pass on the result. Three libraries,
each split among the three agents in two ways:

- **by files**: each agent rebuilds some source files. The parts do not
  overlap.
- **by tests**: each agent makes some test files pass and may change any file
  of the library. The parts meet in the same files, as the features of the
  to-do list do.

The agents get a repository with a single commit (the stubs: the original is
the parent of the stubbed commit, so no history) and `./run_tests`, the only
command they may run (pytest, on that tree's own code). After the work (and
the merge), if a test that passes on the original fails, one more agent is
asked to make it pass ("integrate"). The score is taken before and after it,
so the cost of putting the parts together shows on its own.

    python3 tools/commit0_compare.py --selfcheck          # builds ~/.cache/kiri/commit0, no agents
    python3 tools/commit0_compare.py target/release/kiri results/ --repos tinydb,marshmallow,cookiecutter

### Results (2026-12-01, Sonnet, one run each)

Every run ended with at least 98.6% of the tests passing. Wall time in
seconds and cost; in brackets, conflict hunks for `worktree`, and for the
others the score after the work when it was low:

| Library (lines taken out) | one | files: worktree | kiri | shared | tests: worktree | kiri | shared |
|---|---|---|---|---|---|---|---|
| tinydb (~1,100) | 195 $0.62 | 111 $0.71 (0) | **108 $0.60** | 110 $0.76 | 261 $1.08 (17) | **84 $0.55** | 131 $0.93 |
| marshmallow (~3,000) | 494 $1.73 | 283 $1.66 (0) | **163 $1.36** | 332 $2.31 | 748 $4.38 (117) | 315 $2.08 | **196 $1.75** |
| cookiecutter (~1,700) | 515 $1.61 | 293 $1.66 (0) | **223 $1.25** | 262 $1.45 | 384 $1.77 (3) | **225 $1.46** | 646 $1.73 (0.54) |
| all three | 1,204 $3.96 | 687 $4.03 | **494 $3.21** | 704 $4.52 | 1,393 $7.23 | **624 $4.09** | 973 $4.41 |

What these say:

- **At this size splitting pays.** With `kiri`, three agents took 41% of
  one agent's time at 81% of its cost (by files), or 52% of the time at the
  same cost (by tests).
- **When the parts meet in the same files, worktrees pay at the merge.** By
  tests, `worktree` took 2.2 times `kiri`'s time and 1.8 times its cost; on
  marshmallow it hit 117 conflict hunks, spent 204 s merging, and was slower
  and dearer than one agent.
- **When they do not, the merge is free but the joints are not.** By files
  there were no conflicts, but each agent built its part without the others'
  code: right after the merge, marshmallow scored 0.74 and cookiecutter 0.89
  (`kiri`: 0.97 to 1.0), and the integrating agent spent 81 to 106 s fixing
  the joints. This is the split CAID uses.
- **`kiri` was fastest and cheapest in five of the six cells**, `shared` in
  the sixth. With one run each, and with no separation of the reasons (edits
  refused by range rather than by file, or the tools that do several edits in
  one call), this is a direction, not a result. Claude Code's Edit refused an
  edit because the file had changed since it was read only 7 times in all
  the runs; most tool errors were commands the agents were not allowed to run.
- The slow `shared` run on cookiecutter (by tests) is one agent's doing: it
  wrote its implementation into a script outside the repository, was not
  allowed to run it, and stopped without applying it. The integrating agent
  then did the work.
- Scores reach about 1.0 everywhere (these libraries are easy for Sonnet), so
  the arms differ only in time and cost. The papers average 16 libraries with
  other agents and models; the numbers do not line up with theirs directly.
- **Harder libraries and a weaker model did not lower the score** (2026-12-03,
  one agent, one run each): Sonnet on imapclient (~2,100 lines taken out) in
  9.5 minutes, babel (~6,600) in 24, jinja (~9,400) in 25; Haiku on
  marshmallow in 8.6 and cookiecutter in 14. All scored 0.998 to 1.0. These
  libraries are well known, so the model likely remembers their code. To
  compare scores, every arm is therefore given the same time and scored when
  it runs out (`--deadline`): a fixed number of seconds per library, the same
  for every model, about half of what one Sonnet agent took to a full score
  (tinydb 100 s, marshmallow 250 s, cookiecutter 260 s).

### Next

More runs of each cell, runs with `--deadline` (the scores at a fixed time,
since harder libraries and a weaker model still reached about 1.0), and
separating the reasons for the difference between `kiri` and `shared`. The
to-do list stays as the quick version.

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
   that sit on another agent's uncommitted change. On Commit0 (the
   `kiri-commit` arm below), the agents' work was split into per-agent
   commits in 15 of 18 runs; there was one deadlock (two agents edited the
   same place in turn, and each waited for the other) and one bug (#205,
   fixed), and in the last run an agent never committed. The commits before
   the last one mostly fail the tests.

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

### Method in detail

**The libraries.** The rows of `wentingzhao/commit0_combined` on Hugging Face
(the Commit0 dataset), fetched once and kept. For each library, its own
repository is cloned, the stubbed tree is its `base_commit` and the
original its `reference_commit`. Each has a virtual environment (uv,
Python 3.10, the row's install steps). The score counts only the tests that
pass on the original in that environment (`--selfcheck` builds all this and
checks that the stubs score low, the original scores 1, and the parts cover
every stubbed file):

| Library | Original commit | Tests passing on the original | Source |
|---|---|---|---|
| tinydb | `429b27a513` | 201 | `tinydb/` |
| marshmallow | `b9646e326c` | 1,229 | `src/marshmallow/` |
| cookiecutter | `da0df9d3a0` | 367 | `cookiecutter/` |

**The parts.** By files, the source files are split in three of about the
same number of lines in the original; by tests, the test files are split in
three, the third part taking every test file not named in the other two
(`SPLITS` and `TEST_SPLITS` in the script):

| Library | by files | by tests |
|---|---|---|
| tinydb | `table.py` / `queries.py` `operations.py` `utils.py` / `database.py` `storages.py` `middlewares.py` `mypy_plugin.py` | `test_tinydb.py` / `test_queries.py` `test_operations.py` `test_utils.py` / the rest |
| marshmallow | `fields.py` / `schema.py` `decorators.py` `class_registry.py` / `utils.py` `validate.py` `error_store.py` `base.py` `orderedset.py` `exceptions.py` `types.py` `warnings.py` | `test_deserialization.py` `test_registry.py` `test_exceptions.py` `test_version_attributes.py` / `test_schema.py` `test_serialization.py` `test_decorators.py` `test_options.py` `test_error_store.py` / the rest |
| cookiecutter | `generate.py` `hooks.py` `environment.py` `extensions.py` `find.py` / `prompt.py` `cli.py` `config.py` `log.py` / `main.py` `repository.py` `vcs.py` `zipfile.py` `replay.py` `utils.py` `exceptions.py` | 15 files on generating and hooks / 7 on prompts and the CLI / the rest |

**What an agent gets.** A fresh copy of the stubbed repository with one
commit (no history), and a prompt (`work_prompt` in the script) that says:
this is the library with the bodies of its functions taken out; implement
your part again (by files: these files; by tests: what makes these test
files pass, changing any file of the library); run the tests with
`./run_tests` or `./run_tests ARGS` and no other command; do not change the
tests; two other agents do the rest at the same time (named), either in a
copy of their own whose work will be merged afterwards (`worktree`) or in
this same directory, where files will change under you (`kiri`, `shared`);
do not commit. `./run_tests` runs pytest with this tree's sources first on
the path, so each worktree tests its own code.

"No other command" is asked, not enforced. Claude Code lets read-only
shell commands through without a permission, and with `--permission-mode
acceptEdits` (the arms with the standard tools) also commands that change
files in the working directory: one agent alone on kiri's own code (below)
ran Bash 48 times, `./run_tests` only 10 of them, and edited with `sed -i`.
The kiri arms run without `acceptEdits`, so only read-only commands get
through there.

Every agent is a separate `claude -p` (Claude Code, headless) with the
model `claude-sonnet-5-5`, `--output-format stream-json`, no user or
project settings (`--setting-sources ""`), only the MCP servers given
(`--strict-mcp-config`), at most $20 and 2,400 s (without `--deadline`).
Its tools are exactly:

| Arm | Tools |
|---|---|
| `one`, `worktree`, `shared` | Read, Edit, Write, and Bash for `./run_tests` only |
| `kiri` | kiri's tools through the bridge (`plugin/kiri_mcp.py`), not `kiri_fog` or `kiri_commit`, and Bash for `./run_tests` |
| `kiri-commit` | kiri's tools but `kiri_fog`, `kiri_commit` included, and Bash for `./run_tests` |

**The arms, step by step.**

- `one`: one agent does the whole library.
- `shared`: the three agents run at once in one directory.
- `kiri`: a kiri with a screen is started in the repository (`--listen`,
  in a pseudo-terminal), the deep fog is raised, and the three agents run
  at once through it. When all are done the fog is cleared and every
  changed file is saved.
- `kiri-commit`: the same with no fog; each agent is told to commit its
  own changes with `kiri_commit` when its part, or a piece of it, works,
  and to call it again with `wait_seconds` 120 when it is refused (the
  bridge commits on HEAD: `--commit-head`, no push).
- `worktree`: one git worktree and branch per part. The three agents run at
  once, each in its own worktree; then each worktree is committed, and the
  branches are merged into the repository one after the other in the order
  of the parts. A merge that stops with conflicts goes to one more agent
  (`merge_prompt`: resolve them so that all of it works, run the tests,
  `git add` and `git commit`; it may run those git commands too). If
  conflict markers are left, the merge is aborted and that branch stays
  out.

Then, in every arm: the tests are put back as they were given (an agent
may have changed them; this is recorded), the work is committed, and the
score is taken. If any test that passes on the original fails, one more
agent integrates (`integrate_prompt`: some tests still fail; find out why
and fix the library, running the tests until they pass or nothing more can
be fixed; `./run_tests` only; do not change the tests). The tests are put
back again and the final score is taken.

**What is measured.** Wall time from the start of the work to the final
score (the copy of the repository and the virtual environment are made
before it), each phase's time, and cost as Claude Code reports it
(`total_cost_usd`) summed over the agents. Also the merge conflicts (files
and hunks), the edits kiri refused (409, from the bridge's log), the tools
each agent called, and the longest wait for the model. The runs go one at a
time, in the order: for each repetition, for each library, `one`, then by
files `worktree`, `kiri`, `shared`, then by tests the same three.

**With `--deadline`.** A run has a fixed time in all, the same for every arm
and model: tinydb 100 s, marshmallow 250 s, cookiecutter 260 s (about half
of what one Sonnet agent took to a full score). Agents are stopped (their
process group killed) when the time runs out; a merge or integration
starts only with time left; a merge with no time left to resolve is
aborted. The score is that of what is there at the end. A stopped agent's
cost is not recorded.

**Runs not recorded.** A run is stopped and not recorded, to be run again,
when an agent's answer came from an API error (a usage limit, an expired
login), two or more answers were cut off mid-stream, or one answer took
five minutes or more to come (`usable` in `tools/agent_compare.py`; 900 s
on kiri's own code, where agents thought for longer: `STALLS`). It is
checked at the end of each phase. A run during which the Mac slept is
stopped too: the wall clock and the monotonic clock (which stops in sleep)
are compared (`Slept`, from 2026-12-08; before that, runs that did not stop
at the deadline because the Mac slept were dropped by hand). A file the fog
cleared that cannot be saved (an agent's scratch file outside the
repository) is skipped and named in the result (`fog_unsaved`).

**Where it ran.** An Apple M3 Mac (24 GB), one run at a time. Claude Code
2.1.331 in the runs whose transcripts were kept (runs 2 and 3 and the
deadline runs; the transcripts of run 1, 2026-12-01, were not kept).

### Results (Sonnet, three runs each: 2026-12-01, and twice on 2026-12-03 and 04)

62 of the 63 runs ended with at least 98% of the tests passing (the other
one is below). Wall time in seconds and cost, the mean of the three runs; in
brackets, the mean number of conflict hunks for `worktree`. The totals are
summed before rounding:

| Library (lines taken out) | one | files: worktree | kiri | shared | tests: worktree | kiri | shared |
|---|---|---|---|---|---|---|---|
| tinydb (~1,100) | 214 $0.60 | 124 $0.70 (0) | **84 $0.54** | 126 $0.76 | 199 $0.90 (8) | **118 $0.63** | 137 $0.88 |
| marshmallow (~3,000) | 549 $1.68 | 339 $1.86 (0) | **183 $1.50** | 454 $2.09 | 683 $4.12 (82) | 449 $2.03 | **425 $1.99** |
| cookiecutter (~1,700) | 517 $1.55 | 278 $1.56 (0) | **234 $1.19** | 258 $1.43 | 401 $1.84 (4) | **231 $1.41** | 424 $1.81 |
| all three | 1,280 $3.82 | 741 $4.12 | **501 $3.23** | 838 $4.29 | 1,284 $6.86 | **799 $4.06** | 987 $4.68 |

The three libraries together, run by run:

| Arm | files: run 1 | run 2 | run 3 | tests: run 1 | run 2 | run 3 |
|---|---|---|---|---|---|---|
| one | 1,204 $3.96 | 1,339 $3.81 | 1,296 $3.70 | (same) | (same) | (same) |
| worktree | 687 $4.04 | 867 $4.40 | 669 $3.91 | 1,393 $7.23 | 1,294 $7.24 | 1,165 $6.11 |
| kiri | **494** $3.21 | **578** $3.70 | **432** $2.78 | **623** $4.09 | **1,151** $4.14 | **623** $3.96 |
| shared | 704 $4.53 | 677 $3.90 | 1,133 $4.44 | 974 $4.41 | 1,195 $4.17 | 793 $5.46 |

What these say:

- **At this size splitting pays.** With `kiri`, three agents took 39% of
  one agent's time at 85% of its cost by files (33% to 43% of the time in
  each run), and 62% of the time at 106% of the cost by tests.
- **When the parts meet in the same files, worktrees pay at the merge.** By
  tests, `worktree` took 1.6 times `kiri`'s time and 1.7 times its cost (1.5
  to 1.8 times in each run). The merges took 351, 458 and 228 s (137, 92 and
  53 conflict hunks; on marshmallow 117, 83 and 45), and even the work before
  the merge cost 1.3 to 1.5 times as much, likely because each agent wrote
  the same source in its own worktree (not checked file by file). On
  marshmallow, `worktree` was slower and dearer than one agent in all three
  runs.
- **When they do not, the merge is free but the joints are not.** By files
  there were no conflicts in any of the nine runs, but each agent built its
  part without the others' code. Right after the work (and the merge):

  | Arm | median score | lowest | integration, nine runs |
  |---|---|---|---|
  | one | 0.998 | 0.883 | 190 s |
  | worktree (no conflicts) | **0.928** | **0.313** | **730 s** |
  | kiri | 0.990 | 0.845 | 346 s |
  | shared | 0.985 | 0.886 | 379 s |

  Every arm sometimes needs a little integration, even one agent. `worktree`
  falls the furthest: three of its nine runs were below 0.75. This is the
  split CAID uses.
- **`kiri` had the lowest mean time and cost in five of the six cells.** On
  marshmallow by tests, `shared` was slightly ahead (425 s $1.99 against
  449 s $2.03), and that cell swings the most (`kiri` 315, 704 and 330 s;
  `shared` 196, 747 and 333 s). The time by tests swings in general: in the
  second run the three arms that split landed between 1,151 and 1,294 s. The
  reasons for the difference between `kiri` and `shared` are not separated
  (edits refused by range rather than by file, or the tools that do several
  edits in one call). Claude Code's Edit refused an edit because the file had
  changed since it was read 13 times in the 42 runs whose transcripts were
  kept (runs 2 and 3), 11 of them in one run; most tool errors were commands
  the agents were not allowed to run.
- **The diff to review is bigger with worktrees.** By files, `worktree`
  added more lines than `kiri` in seven of the nine runs (0.99 to 1.85 times;
  on cookiecutter 1,443 and 1,452 lines against `kiri`'s 780 and 784, and one
  agent's 773 and 781): duplicated work and the integration's fixes. By
  tests it varies. The hardest part to review is the merge resolution: the
  117, 83 and 45 hunks on marshmallow were resolved by an agent and seen by
  no one.
- **Per-branch CI is not a unit when one task is split.** A branch alone has
  the other parts still stubbed; CI means something only after integration,
  whatever the arm. "Each worktree can run its own CI" holds for independent
  tasks.
- The agents ran the tests about as often in every arm that splits (8 to 56
  times per run, the three agents together; one agent 4 to 12 times, in runs
  2 and 3). With `kiri` and `shared`, they run on a tree that holds the
  others' half-done work.
- The one low final score (cookiecutter by files, `kiri`, run 3: 0.858) is
  the agents' bug, not the split: their code deleted 46 of the tests'
  fixture files (`cookiecutter.json` and others) whenever the tests ran
  (checked by running the tests on a copy of that run's repository). The
  integrating agent took this for a problem of the environment and did not
  fix it.
- The slow `shared` run on cookiecutter by tests (run 1, 646 s) is one
  agent's doing: it wrote its implementation into a script outside the
  repository, was not allowed to run it, and stopped without applying it.
  The integrating agent then did the work.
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
- **With the deadline, `kiri` held up best** (Sonnet, three runs each: one
  on 2026-12-03, two on 2026-12-07). The median score of the three when the
  time ran out (by files / by tests), and how many runs fell below 0.5:

  | Arm | tinydb | marshmallow | cookiecutter | below 0.5 | mean |
  |---|---|---|---|---|---|
  | one | 0.065 | 0.0 | 0.428 | 8 of 9 | 0.17 |
  | worktree | 0.930 / 0.219 | 0.998 / 0.0 | 1.0 / 0.550 | 8 of 18 | 0.82 / 0.31 |
  | kiri | 1.0 / 1.0 | 0.998 / 0.906 | 0.989 / 0.995 | 2 of 18 | 0.87 / 0.88 |
  | shared | 1.0 / 0.990 | 0.874 / 0.0 | 0.989 / 0.989 | 5 of 18 | 0.86 / 0.57 |

  The difference is by tests: `worktree` fell below 0.5 in six of nine runs,
  `shared` in four, `kiri` in one. By files the three arms were about even.
  The runs at 0 or 0.219 had code that was half written when the time ran
  out: the tests could not import it, or a base class was unfinished
  (checked on some of them, `kiri`'s two included). On marshmallow one
  missing name stops the tests' conftest from importing and scores 0, so its
  scores at the deadline are nearly all or nothing; `kiri` too scored 0
  twice there. `worktree` on marshmallow by tests spent all its time on the
  work in all three runs and was stopped with its conflicts (20 to 36 hunks)
  unresolved. `kiri` finished before the deadline in 11 of 18 runs, `shared` in
  5, `worktree` in 3. The cost of an agent that is stopped is not recorded,
  so costs are not compared here. Three runs of runs 2 and 3 that did not
  stop at the deadline because the Mac slept were dropped and run again.

### Commits per agent (`kiri-commit`)

The `kiri-commit` arm (`--only /kiri-commit/`; 2026-12-07, Sonnet, three
runs of each library by tests and by files, 18 in all) runs the agents
without the fog: each commits its own changes with `kiri_commit`. The first
run by files used the bridge before the bug below (#205) was fixed, so runs
2 and 3 by files were run after the fix. Time and cost, the three libraries
together:

| Split | `kiri` (fog, mean of 3) | `kiri-commit` | final scores |
|---|---|---|---|
| by tests | 799 s $4.06 | 782 s $4.07 (mean of 3) | all nine 0.995 or more |
| by files | 501 s $3.23 | 554 s $3.48 (mean of the 2 runs after the fix; the first: 1,347 s $3.21) | all nine 0.98 or more |

- **In 15 of the 18 runs the work was split into per-agent commits**: each
  agent committed only its own changes, and nothing was left in the work
  tree (but for final newlines, below). 53 of the 54 agents committed once or
  twice. The six runs by files after the fix had no refusals at all.
- **One deadlock and one bug.** Changes were left in three runs:
  - marshmallow by tests (deadlock): two agents edited the same place in
    `utils.py` in turn, so each one's change sat on the other's uncommitted
    change. Both waited (422 s and 361 s) and three files were left. kiri
    refuses rather than commit another agent's change along with yours (a
    decision of 2026-11-19), and this is where that ends. Now, when an agent
    waits and is refused at the same place as after its last wait,
    `kiri_commit` says that waiting may not help and to leave those changes
    to the person (#206).
  - cookiecutter by files, run 1 (bug): one file was refused again and again
    (271 s of waiting). An agent sent a string's `'\r\n'` as raw control
    characters; kiri turned the CR LF into LF, but the bridge's record kept
    the CR, so when the agent later changed those lines, the bridge took
    them for someone else's change. Fixed (#205).
  - cookiecutter by tests: one agent finished without calling
    `kiri_commit` (nine files).
- kiri adds the final newline when it saves a file that has none (the
  stubs). That newline is in no agent's changes, so in all 18 runs 6 to 15
  files kept just that difference.
- **The commits before the last one fail the tests.** Checked out one by
  one, 38 of the 40 commits before each run's last scored 0 to 0.65; in the
  15 runs that left nothing, only all the agents' commits together reached
  0.74 to 0.998 (the integration fixed the rest). Some of these trees were
  never on the disk. When one task is split, per-agent commits show who did
  what, but are not units that can be tested one at a time (like per-branch
  CI above).
- **Time and cost are close to the fog's.** By tests about the same; by
  files (after the fix) 1.1 times the time and 1.08 times the cost. The
  first run by files was long because cookiecutter waited on the bug and
  marshmallow's work itself took 691 s with no refusals (not looked into;
  154 s and 119 s in the runs after).

**How often the deadlock comes** (comparison 6, E6, #213; 2026-12-07 to
09). marshmallow by tests, where the parts overlap the most, six runs with
each bridge as it was fixed (tinydb and cookiecutter by tests, three runs
each, had none):

| Bridge | runs that left changes | runs where an agent waited and gave up | commits in the wrong function |
|---|---|---|---|
| with #206 | 2 of 6 | 2 | 0 |
| #216 fixed | 3 of 6 | 3 | 2 (#217) |
| #217 fixed | 4 of 6 | 3 | 0 |

- Every deadlock was in `exceptions.py` (`messages_dict`, which both
  agents' tests need).
- **#206's answer works.** An agent that got it stopped waiting, committed
  the rest with `paths`, and said in its last reply what it had left.
- **Most deadlocks start with an agent leaving its own change out of
  `paths`.** Another agent's change sits on it and waits for a commit that
  never comes. Since #216 the answer names the changes left out; the agents
  read past it, and the rate did not change.
- `kiri_commit` put a change into another function of the same shape in a
  file of stubbed functions (#217, fixed). It did not happen in the 18 runs
  of comparison 5 or the 12 runs of E6 before #216.
- A new kind of deadlock, once: two agents added the same methods at the
  same place, and one deleted the other's copy as a duplicate. The deleting
  change (it removes someone else's uncommitted lines) can never apply
  (#219).
- Every run ended at 0.9984: the integration committed what was left.

### A task the model does not know: kiri itself

The Commit0 libraries are well known, so the model likely remembers them.
Comparison 6, E5 (#212; `--repos kiri`, [`tools/kiri_task.py`](../kiri_task.py))
uses kiri, written from 2026-11-18. In kiri 0aaa849, the bodies of 56
functions of `motion.rs`, `vblock.rs`, `search.rs` and `format.rs` are
`todo!()` (about 1,680 lines). The main score is the share of the 721
differential test cases (`tools/vim_compat.py`) that stop matching Neovim
without them and match again; the share of the 86 unit tests that fail
without them is recorded beside it. By tests only (the 721 cases in three
parts; any file may change), Sonnet, three runs each, no deadline
(2026-12-08 and 09).

All 15 runs scored 1.0 (the cases 1.0, the unit tests 1.0, and none of the
cases that matched before broken). Median of the three runs, the range in
brackets:

| Arm | time | cost |
|---|---|---|
| one | 1,853 s (1,684 to 2,125) | **$4.59** (3.97 to 4.93) |
| worktree | 1,826 s (1,596 to 2,911; merge 293 to 621 s, 119 to 137 conflict hunks) | $8.81 (8.75 to 11.85) |
| kiri (fog) | 1,218 s (1,171 to 1,465) | $8.79 (8.19 to 10.26) |
| kiri-commit | 1,266 s (1,146 to 1,337) | $8.18 (7.16 to 8.90) |
| shared | **1,120 s** (830 to 1,386) | $7.31 (5.87 to 9.32) |

- **One agent reached a full score on code it does not know, given the
  time** (about 30 minutes).
- **The three arms that share the tree were 30 to 40% faster than one agent
  and than worktrees.** All nine of their runs finished before any
  `worktree` run. The work before the merge was longer with worktrees too
  (1,258 to 2,242 s).
- **Splitting cost 1.6 to 2 times one agent's cost in every arm**, more
  than on Commit0 by tests (`kiri`: 1.06 times).
- **`kiri` and `shared` did not differ in three runs** (the ranges overlap;
  the medians lean to `shared`), unlike on Commit0. Two things differ here:
  the three agents build Rust in one shared target, and the arms with the
  standard tools could also edit through the shell (above).
- `kiri-commit` committed all the work per agent in all three runs and left
  nothing in the tree.
- The runs with a deadline were not run: the runs without one had used the
  budget (decided with the user).

### Another model: Haiku

Comparison 6, E7 (#214; `--model haiku`): the three Commit0 libraries, the
same cells as with Sonnet, three runs each, no deadline (2026-12-14 to 16;
63 runs, $38.71). Every final score was 0.99 or more. The mean of the three
runs, the libraries summed (in brackets, Sonnet's "all three" row above):

| Arm | time | cost | score right after the work (median / lowest) |
|---|---|---|---|
| one | 1,445 s (1,280) | $1.96 ($3.82) | 1.000 / 0.998 |
| files: worktree | 992 s (741) | $1.08 ($4.12) | 0.940 / 0.0 |
| files: kiri | 1,238 s (501) | $1.15 ($3.23) | 0.984 / 0.860 |
| files: shared | **837 s** (838) | **$1.05** ($4.29) | 0.998 / 0.0 |
| tests: worktree | 1,923 s (1,284) | $3.19 ($6.86) | 0.998 / 0.981 |
| tests: kiri | 1,203 s (799) | $2.18 ($4.06) | 0.990 / 0.973 |
| tests: shared | **1,078 s** (987) | $2.30 ($4.68) | 0.990 / 0.965 |

- **As with Sonnet**: by tests, `worktree` was the slowest and dearest (1.6
  times `kiri`'s time, 1.5 times its cost; 92 conflict hunks on marshmallow
  on average). By files, `worktree` merged with no conflicts and still fell
  right after the merge (two of nine runs below 0.75). Splitting was faster
  than one agent.
- **Unlike Sonnet**: `shared` was the fastest by files and by tests, `kiri`
  second. `kiri` led only on Sonnet's Commit0 (on kiri's own code the two
  were even).
- `kiri` by files is slow mostly because of one run (marshmallow, 1,322 s;
  the other two 385 and 309 s). One agent kept waiting with
  `kiri_wait_changes` for another agent's file, but that agent had already
  finished, and the last wait of 900 s ended with nothing changed.
  `kiri_wait_changes` waits without looking at whether anyone is still at
  work (#236). Without that run, `kiri` by files is about 910 s.
- Haiku cost 30 to 50% of Sonnet (about 10% on tinydb). Split by files, it
  cost less than one agent ($1.05 to $1.15 against $1.96); with Sonnet about
  the same or more.
- In one run Haiku's cookiecutter made nested directories under the test
  fixtures at every test run, deeper than `git clean` can walk; the clean-up
  now removes untracked directories first. Runs with a deadline and with
  Opus are not done yet.

### Parts that do not touch each other

The parts above are tied together (even by files, one part's code is used by
another part's tests). Comparison 6, E1 (#208; `--split independent`) asks
whether sharing the tree costs anything when the parts are unrelated. It
starts from cookiecutter's original with only `cli.py`, `vcs.py` and
`zipfile.py` stubbed (about 190, 90 and 100 lines), one to each agent; their
stubs break 87 tests (41, 30, 16), no test by two parts (`--selfcheck
--split independent` checks this). Of nine libraries looked at on
2026-12-16, this was the only such set of a fair size (in the others the
modules call each other, or the parts were a few lines). Arms: one,
`worktree`, `kiri-commit`, `shared`; Sonnet, five runs each (20 runs,
$4.84). Every run made all 87 pass:

| Arm | time (median, range of five) | cost (median) |
|---|---|---|
| one | 72 s (71 to 97) | $0.19 |
| worktree | 45 s (43 to 54; merge 0 s, no conflicts) | $0.26 |
| kiri-commit | **40 s** (32 to 48) | **$0.20** |
| shared | 49 s (42 to 58) | $0.28 |

- **Sharing cost nothing.** `kiri-commit` was the fastest of the arms that
  split, at about one agent's cost; `shared` was about as fast as
  `worktree`.
- **Per-agent commits are units that can be tested.** In all five
  `kiri-commit` runs the three agents committed once each and left nothing;
  at each commit the tests of the parts committed so far all passed (unlike
  the tied parts above, where the commits before the last failed). Each
  `worktree` branch alone passed its own part's tests too, but for one test
  that needs a fixture file git does not track (a worktree does not have
  it).
- **No agent saw another part's tests fail.** Of the agents' `./run_tests`
  calls (`kiri-commit` 30, `shared` 54, `worktree` 46), none showed another
  part's test failing: they ran their own part's tests.
- A small task (about a minute a run), and one library; the differences are
  seconds.

### Next

Separating the reasons for the difference between `kiri` and `shared`
(on Sonnet's Commit0 `kiri` led; on kiri's own code they were even; with
Haiku `shared` led), with the shell
kept from editing in the arms with the standard tools. Keeping agents from
leaving their own changes out of `paths` (#213). The to-do list stays as the
quick version.

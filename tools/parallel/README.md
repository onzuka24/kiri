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

## Results

Not yet.

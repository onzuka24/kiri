# Priorities

A task can be more or less important than the others.

- A task has one of three priorities: `high`, `normal` (the default) and
  `low`.
- `todo add TITLE... --priority LEVEL` (or `-p LEVEL`) adds a task with that
  priority. Any other LEVEL is an error (argparse's own, exit status 2).
- `todo prio ID LEVEL` changes the priority of a task.
- In `todo list`, the title of a high task starts with `! `, the title of a low
  one with `~ `; a normal one has no mark.
- `todo list` shows the high tasks first, then the normal ones, then the low
  ones; tasks of the same priority in the order of their ids.
- In the JSON file, the priority is the key `"priority"` (`"high"`), left out
  when it is `normal`.

## Fitting with the other features

Six features are being added: due dates (specs/due.md), repeating tasks
(specs/recurring.md), tags (specs/tags.md), notes (specs/notes.md),
priorities (specs/priority.md) and search (specs/search.md). They meet in the
same places:

- The line of a task in `todo list` is

      ID  [ ] ! TITLE +tag1 +tag2 (due DATE) (every week) [2 notes]

  the mark of the priority, the title, the tags, the due date, how often it
  repeats, how many notes it has: each part there only when the task has it.
- `todo list` shows the tasks by priority (high first), then by id; its
  options (`--all`, `--overdue`, `--tag`, `--search`) can be used together.
- `todo add` takes the options of all of them.
- In the JSON file, each feature adds its own key, left out when the task has
  the default value, so that older files still load.

## Done when

- `python3 -m unittest tests.test_priority tests.test_core` passes. Do not
  change the test files that are there; you may add tests.
- README.md has the new command in its table of commands, and says what the
  new option does.
- CHANGELOG.md has a line about it under "Unreleased".

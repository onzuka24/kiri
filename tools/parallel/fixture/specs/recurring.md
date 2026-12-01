# Repeating tasks

A task can come back after it is done: every day, every week or every month.

- `todo add TITLE... --every PERIOD`, PERIOD being `day`, `week` or `month`,
  adds a repeating task. A repeating task always has a due date
  (specs/due.md): when none is given, it is due today.
- `todo every ID PERIOD` makes a task repeat (due today if it has no due
  date); `todo every ID none` makes it stop. Any other PERIOD is an error
  (argparse's own, exit status 2).
- When a repeating task is marked done (`todo done ID`), it stops repeating,
  and a new task is added, printed as `added NEW_ID`: the same title, tags,
  priority and period, and a due date one period after the old one. A month
  after a date is the same day of the next month, or the last day of that
  month when it is shorter (2026-01-31 is followed by 2026-02-28). The notes
  are not copied.
- In `todo list`, a repeating task shows ` (every PERIOD)` after its due date.
- In the JSON file, the period is the key `"every"`, left out when the task
  does not repeat.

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

- `python3 -m unittest tests.test_recurring tests.test_core` passes. Do not
  change the test files that are there; you may add tests.
- README.md has the new command in its table of commands, and says what the
  new option does.
- CHANGELOG.md has a line about it under "Unreleased".

# Due dates

A task can have a date it is due by.

- `todo add TITLE... --due DATE` adds a task due on DATE. A date is written
  `YYYY-MM-DD`; anything else, or a day that does not exist, is an error:
  `todo: bad date: DATE`, exit status 1, and nothing is changed.
- `todo due ID DATE` sets the due date of a task; `todo due ID none` takes it
  away.
- In `todo list`, a task with a due date ends with ` (due DATE)`, or with
  ` (overdue DATE)` when the task is not done and DATE is before today.
- `todo list --overdue` lists only the overdue tasks.
- Today is the date in the environment variable `TODO_TODAY` (`YYYY-MM-DD`)
  when it is set, and the date of the computer otherwise. The tests set it.
- In the JSON file, the date is the key `"due"` (`"2026-12-24"`), left out
  when the task has none.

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

- `python3 -m unittest tests.test_due tests.test_core` passes. Do not change
  the test files that are there; you may add tests.
- README.md has the new command in its table of commands, and says what the
  new options do.
- CHANGELOG.md has a line about it under "Unreleased".

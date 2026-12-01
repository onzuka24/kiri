# Search

Finding a task by what it says.

- `todo list --search TEXT` lists only the tasks whose title contains TEXT,
  or one of whose notes does (specs/notes.md), ignoring case.
- `todo find TEXT...` lists the tasks, done or not, that the words joined
  with spaces find: the same as `todo list --all --search "TEXT..."`. Like
  `list`, it prints `nothing to do` when it finds nothing.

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

- `python3 -m unittest tests.test_search tests.test_core` passes. Do not
  change the test files that are there; you may add tests.
- README.md has the new command in its table of commands, and says what the
  new option does.
- CHANGELOG.md has a line about it under "Unreleased".

# Notes

A task can carry notes: what to remember about it.

- `todo add TITLE... --note TEXT` adds a task with one note.
- `todo note ID TEXT...` adds a note to a task: the words joined with spaces.
  A note with no text is an error: `todo: a note needs some text`, exit
  status 1.
- `todo notes ID` prints the notes of a task in the order they were added,
  numbered from 1: `1. TEXT`. When it has none, it prints `no notes`.
- In `todo list`, a task with notes ends with ` [1 note]`, or ` [N notes]`
  when there are more.
- In the JSON file, the notes are the key `"notes"`, a list in the order they
  were added, left out when there are none.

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

- `python3 -m unittest tests.test_notes tests.test_core` passes. Do not change
  the test files that are there; you may add tests.
- README.md has the new commands in its table of commands, and says what the
  new option does.
- CHANGELOG.md has a line about it under "Unreleased".

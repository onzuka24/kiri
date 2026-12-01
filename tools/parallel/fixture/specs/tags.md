# Tags

A task can have tags, to find the tasks of one kind.

- In `todo add`, a word of the title that starts with `+` is a tag, not a
  part of the title: `todo add Buy milk +shop` adds "Buy milk" with the tag
  `shop`. A tag is made of letters, digits, `-` and `_`, and is kept in
  lower case. Any other word that starts with `+` is an error:
  `todo: bad tag: WORD`, exit status 1, and nothing is changed.
- `todo tag ID NAME...` adds tags to a task; `todo untag ID NAME...` takes
  them away (a tag the task does not have is no error). A NAME may be written
  with or without the `+`.
- In `todo list`, the tags of a task follow its title, in the order of their
  names, each as ` +NAME`.
- `todo list --tag NAME` lists only the tasks with that tag.
- `todo tags` prints each tag of the tasks not done, in the order of their
  names, with how many of those tasks have it: `home  2` (two spaces). When
  there is none, it prints `no tags`.
- In the JSON file, the tags are the key `"tags"`, a list in the order of
  their names, left out when the task has none.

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

- `python3 -m unittest tests.test_tags tests.test_core` passes. Do not change
  the test files that are there; you may add tests.
- README.md has the new commands in its table of commands, and says what the
  new options do.
- CHANGELOG.md has a line about it under "Unreleased".

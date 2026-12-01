# todo

A small to-do list for the command line. Python 3.10 or later, nothing else.

    python3 -m todo add Buy milk
    python3 -m todo list

The list is kept in `todo.json` in the current directory, or in the file named
by the environment variable `TODO_FILE`.

## Commands

| Command | What it does |
|---|---|
| `add TITLE... [--due DATE] [--every PERIOD] [--priority LEVEL] [--note TEXT]` | Add a task. Words of the title that start with `+` are tags. |
| `list [--all] [--overdue] [--tag NAME] [--search TEXT]` | List the tasks not done yet; `--all` lists the done ones too, `--overdue` only the overdue ones, `--tag` only those with the tag, `--search` only those whose title or notes contain the text. |
| `done ID` | Mark a task done. |
| `reopen ID` | Mark a task not done. |
| `edit ID TITLE...` | Change the title of a task. |
| `rm ID` | Remove a task. |
| `due ID DATE` | Set the due date of a task (`none` takes it away). |
| `tag ID NAME...` | Add tags to a task. |
| `untag ID NAME...` | Take tags from a task. |
| `tags` | The tags of the tasks not done, with how many tasks have each. |
| `prio ID LEVEL` | Change the priority of a task: `high`, `normal` or `low`. |
| `every ID PERIOD` | Make a task repeat every `day`, `week` or `month` (`none` stops it). |
| `note ID TEXT...` | Add a note to a task. |
| `notes ID` | The notes of a task. |
| `find TEXT...` | The tasks, done or not, whose title or notes contain the text. |

`--due DATE` gives the date a task is due by, as `YYYY-MM-DD`; a task not done
by then is overdue (today is `TODO_TODAY` when it is set). `--priority LEVEL`
(`-p`) is `high`, `normal` (the default) or `low`; `list` shows the high tasks
first. `--every PERIOD` makes a task repeat: when it is done, the next one is
added, due one period later. `--note TEXT` gives the task a note.

`list` shows one line per task: its id, `[x]` when it is done, `!` when it is
high and `~` when it is low, its title, its tags, its due date, how often it
repeats and how many notes it has.

    $ python3 -m todo list --all
      2  [ ] ! Pay rent +home (overdue 2026-11-30) (every month) [1 note]
      1  [x] Buy milk +shop
      3  [ ] ~ Read a book (due 2026-12-24)

## Tests

    python3 -m unittest

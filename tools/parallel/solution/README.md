# todo

A small to-do list for the command line. Python 3.10 or later, nothing else.

    python3 -m todo add Buy milk
    python3 -m todo list

The list is kept in `todo.json` in the current directory, or in the file named
by the environment variable `TODO_FILE`.

## Commands

| Command | What it does |
|---|---|
| `add TITLE... [--due DATE] [--priority LEVEL]` | Add a task. Words of the title that start with `+` are tags. |
| `list [--all] [--overdue] [--tag NAME]` | List the tasks not done yet; `--all` lists the done ones too, `--overdue` only the overdue ones, `--tag` only those with the tag. |
| `done ID` | Mark a task done. |
| `reopen ID` | Mark a task not done. |
| `edit ID TITLE...` | Change the title of a task. |
| `rm ID` | Remove a task. |
| `due ID DATE` | Set the due date of a task (`none` takes it away). |
| `tag ID NAME...` | Add tags to a task. |
| `untag ID NAME...` | Take tags from a task. |
| `tags` | The tags of the tasks not done, with how many tasks have each. |
| `prio ID LEVEL` | Change the priority of a task: `high`, `normal` or `low`. |

`--due DATE` gives the date a task is due by, as `YYYY-MM-DD`; a task not done
by then is overdue (today is `TODO_TODAY` when it is set). `--priority LEVEL`
(`-p`) is `high`, `normal` (the default) or `low`; `list` shows the high tasks
first.

`list` shows one line per task: its id, `[x]` when it is done, `!` when it is
high and `~` when it is low, its title, its tags and its due date.

    $ python3 -m todo list --all
      2  [ ] ! Pay rent +home (overdue 2026-11-30)
      1  [x] Buy milk +shop
      3  [ ] ~ Read a book (due 2026-12-24)

## Tests

    python3 -m unittest

# todo

A small to-do list for the command line. Python 3.10 or later, nothing else.

    python3 -m todo add Buy milk
    python3 -m todo list

The list is kept in `todo.json` in the current directory, or in the file named
by the environment variable `TODO_FILE`.

## Commands

| Command | What it does |
|---|---|
| `add TITLE...` | Add a task. |
| `list [--all]` | List the tasks not done yet; `--all` lists the done ones too. |
| `done ID` | Mark a task done. |
| `reopen ID` | Mark a task not done. |
| `edit ID TITLE...` | Change the title of a task. |
| `rm ID` | Remove a task. |

`list` shows one line per task: its id, `[x]` when it is done, and its title.

    $ python3 -m todo list --all
      1  [x] Buy milk
      2  [ ] Pay rent

## Tests

    python3 -m unittest

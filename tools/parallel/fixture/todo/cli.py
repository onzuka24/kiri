"""The command line: python3 -m todo COMMAND [OPTIONS]."""
import argparse
import sys

from . import VERSION, store
from .model import Task


class Error(Exception):
    """A mistake of the user's: printed without a traceback, exit status 1."""


def find(tasks, id):
    for t in tasks:
        if t.id == id:
            return t
    raise Error(f"no task {id}")


def title_of(words):
    title = " ".join(words).strip()
    if not title:
        raise Error("a task needs a title")
    return title


def format_line(t):
    """One line of `list`: the id, whether the task is done, the title."""
    mark = "x" if t.done else " "
    return f"{t.id:>3}  [{mark}] {t.title}"


def cmd_add(args, tasks):
    t = Task(id=store.next_id(tasks), title=title_of(args.title))
    tasks.append(t)
    print(f"added {t.id}")
    return True


def cmd_list(args, tasks):
    shown = [t for t in tasks if args.all or not t.done]
    for t in shown:
        print(format_line(t))
    if not shown:
        print("nothing to do")
    return False


def cmd_done(args, tasks):
    find(tasks, args.id).done = True
    return True


def cmd_reopen(args, tasks):
    find(tasks, args.id).done = False
    return True


def cmd_edit(args, tasks):
    find(tasks, args.id).title = title_of(args.title)
    return True


def cmd_rm(args, tasks):
    tasks.remove(find(tasks, args.id))
    return True


# Each command returns whether it changed the list (then the list is saved).
COMMANDS = {
    "add": cmd_add,
    "list": cmd_list,
    "done": cmd_done,
    "reopen": cmd_reopen,
    "edit": cmd_edit,
    "rm": cmd_rm,
}


def parser():
    p = argparse.ArgumentParser(prog="todo", description="A small to-do list.")
    p.add_argument("--version", action="version", version=f"todo {VERSION}")
    sub = p.add_subparsers(dest="command", required=True)

    add = sub.add_parser("add", help="add a task")
    add.add_argument("title", nargs="+")

    ls = sub.add_parser("list", help="list the tasks")
    ls.add_argument("--all", action="store_true", help="the done tasks too")

    for name, what in (("done", "mark a task done"), ("reopen", "mark a task not done"), ("rm", "remove a task")):
        s = sub.add_parser(name, help=what)
        s.add_argument("id", type=int)

    edit = sub.add_parser("edit", help="change the title of a task")
    edit.add_argument("id", type=int)
    edit.add_argument("title", nargs="+")
    return p


def main(argv=None):
    args = parser().parse_args(argv)
    tasks = store.load()
    try:
        changed = COMMANDS[args.command](args, tasks)
    except Error as e:
        print(f"todo: {e}", file=sys.stderr)
        return 1
    if changed:
        store.save(tasks)
    return 0

"""The command line: python3 -m todo COMMAND [OPTIONS]."""
import argparse
import calendar
import datetime
import os
import re
import sys

from . import VERSION, store
from .model import LEVELS, Task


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


def parse_date(s):
    try:
        if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", s):
            raise ValueError
        return datetime.date.fromisoformat(s)
    except ValueError:
        raise Error(f"bad date: {s}") from None


def today():
    s = os.environ.get("TODO_TODAY")
    return parse_date(s) if s else datetime.date.today()


def overdue(t):
    return t.due is not None and not t.done and t.due < today()


def tag_name(word):
    name = (word[1:] if word.startswith("+") else word).lower()
    if not re.fullmatch(r"[a-z0-9_-]+", name):
        raise Error(f"bad tag: {word}")
    return name


MARKS = {"high": "! ", "normal": "", "low": "~ "}
PERIODS = ("day", "week", "month")


def after(date, period):
    """The date one period after `date`."""
    if period == "day":
        return date + datetime.timedelta(days=1)
    if period == "week":
        return date + datetime.timedelta(days=7)
    year, month = (date.year + 1, 1) if date.month == 12 else (date.year, date.month + 1)
    return datetime.date(year, month, min(date.day, calendar.monthrange(year, month)[1]))


def found(t, text):
    text = text.lower()
    return text in t.title.lower() or any(text in n.lower() for n in t.notes)


def format_line(t):
    """One line of `list`: the id, whether the task is done, the priority,
    the title, the tags, the due date, the period, the notes."""
    mark = "x" if t.done else " "
    line = f"{t.id:>3}  [{mark}] {MARKS[t.priority]}{t.title}"
    line += "".join(f" +{n}" for n in sorted(t.tags))
    if t.due:
        line += f" ({'overdue' if overdue(t) else 'due'} {t.due.isoformat()})"
    if t.every:
        line += f" (every {t.every})"
    if t.notes:
        line += f" [{len(t.notes)} note{'s' if len(t.notes) > 1 else ''}]"
    return line


def cmd_add(args, tasks):
    tags = sorted({tag_name(w) for w in args.title if w.startswith("+")})
    title = title_of(w for w in args.title if not w.startswith("+"))
    due = parse_date(args.due) if args.due else None
    if args.every and not due:
        due = today()
    t = Task(id=store.next_id(tasks), title=title, due=due, tags=tags, priority=args.priority,
             notes=[args.note] if args.note else [], every=args.every)
    tasks.append(t)
    print(f"added {t.id}")
    return True


def cmd_list(args, tasks):
    shown = [t for t in tasks if args.all or not t.done]
    if args.overdue:
        shown = [t for t in shown if overdue(t)]
    if args.tag:
        name = tag_name(args.tag)
        shown = [t for t in shown if name in t.tags]
    if args.search:
        shown = [t for t in shown if found(t, args.search)]
    show(shown)
    return False


def show(shown):
    shown.sort(key=lambda t: (LEVELS.index(t.priority), t.id))
    for t in shown:
        print(format_line(t))
    if not shown:
        print("nothing to do")


def cmd_find(args, tasks):
    text = " ".join(args.text)
    show([t for t in tasks if found(t, text)])
    return False


def cmd_done(args, tasks):
    t = find(tasks, args.id)
    t.done = True
    if t.every:
        new = Task(id=store.next_id(tasks), title=t.title, due=after(t.due, t.every), tags=list(t.tags),
                   priority=t.priority, every=t.every)
        t.every = None
        tasks.append(new)
        print(f"added {new.id}")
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


def cmd_due(args, tasks):
    t = find(tasks, args.id)
    t.due = None if args.date == "none" else parse_date(args.date)
    return True


def cmd_tag(args, tasks):
    t = find(tasks, args.id)
    t.tags = sorted(set(t.tags) | {tag_name(n) for n in args.names})
    return True


def cmd_untag(args, tasks):
    t = find(tasks, args.id)
    t.tags = sorted(set(t.tags) - {tag_name(n) for n in args.names})
    return True


def cmd_tags(args, tasks):
    counts = {}
    for t in tasks:
        if not t.done:
            for n in t.tags:
                counts[n] = counts.get(n, 0) + 1
    for n in sorted(counts):
        print(f"{n}  {counts[n]}")
    if not counts:
        print("no tags")
    return False


def cmd_prio(args, tasks):
    find(tasks, args.id).priority = args.level
    return True


def cmd_note(args, tasks):
    t = find(tasks, args.id)
    text = " ".join(args.text).strip()
    if not text:
        raise Error("a note needs some text")
    t.notes.append(text)
    return True


def cmd_notes(args, tasks):
    t = find(tasks, args.id)
    for i, n in enumerate(t.notes, 1):
        print(f"{i}. {n}")
    if not t.notes:
        print("no notes")
    return False


def cmd_every(args, tasks):
    t = find(tasks, args.id)
    t.every = None if args.period == "none" else args.period
    if t.every and not t.due:
        t.due = today()
    return True


# Each command returns whether it changed the list (then the list is saved).
COMMANDS = {
    "add": cmd_add,
    "list": cmd_list,
    "done": cmd_done,
    "reopen": cmd_reopen,
    "edit": cmd_edit,
    "rm": cmd_rm,
    "due": cmd_due,
    "tag": cmd_tag,
    "untag": cmd_untag,
    "tags": cmd_tags,
    "prio": cmd_prio,
    "note": cmd_note,
    "notes": cmd_notes,
    "find": cmd_find,
    "every": cmd_every,
}


def parser():
    p = argparse.ArgumentParser(prog="todo", description="A small to-do list.")
    p.add_argument("--version", action="version", version=f"todo {VERSION}")
    sub = p.add_subparsers(dest="command", required=True)

    add = sub.add_parser("add", help="add a task")
    add.add_argument("title", nargs="+")
    add.add_argument("--due", help="the date it is due by, YYYY-MM-DD")
    add.add_argument("-p", "--priority", choices=LEVELS, default="normal")
    add.add_argument("--note", help="a note about the task")
    add.add_argument("--every", choices=PERIODS, help="repeat the task")

    ls = sub.add_parser("list", help="list the tasks")
    ls.add_argument("--all", action="store_true", help="the done tasks too")
    ls.add_argument("--overdue", action="store_true", help="only the overdue tasks")
    ls.add_argument("--tag", help="only the tasks with this tag")
    ls.add_argument("--search", help="only the tasks whose title or notes contain this")

    for name, what in (("done", "mark a task done"), ("reopen", "mark a task not done"), ("rm", "remove a task")):
        s = sub.add_parser(name, help=what)
        s.add_argument("id", type=int)

    edit = sub.add_parser("edit", help="change the title of a task")
    edit.add_argument("id", type=int)
    edit.add_argument("title", nargs="+")

    due = sub.add_parser("due", help="set the due date of a task (none: take it away)")
    due.add_argument("id", type=int)
    due.add_argument("date")

    for name, what in (("tag", "add tags to a task"), ("untag", "take tags from a task")):
        s = sub.add_parser(name, help=what)
        s.add_argument("id", type=int)
        s.add_argument("names", nargs="+")

    sub.add_parser("tags", help="the tags of the tasks not done")

    prio = sub.add_parser("prio", help="change the priority of a task")
    prio.add_argument("id", type=int)
    prio.add_argument("level", choices=LEVELS)

    note = sub.add_parser("note", help="add a note to a task")
    note.add_argument("id", type=int)
    note.add_argument("text", nargs="+")

    notes = sub.add_parser("notes", help="the notes of a task")
    notes.add_argument("id", type=int)

    find_ = sub.add_parser("find", help="the tasks, done or not, whose title or notes contain the words")
    find_.add_argument("text", nargs="+")

    every = sub.add_parser("every", help="make a task repeat (none: stop)")
    every.add_argument("id", type=int)
    every.add_argument("period", choices=(*PERIODS, "none"))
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

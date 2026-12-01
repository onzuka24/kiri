"""The hidden check of comparison 5: run in the repository the agents worked
in, with the fixture it started from.

    cd <repository> && python3 check.py <fixture>

What the agents are not shown: the six features used together (the line
of a task with every part, the options of `list` at once, the order, a
repeating task that keeps its tags and priority, search in the notes), an
older file, the JSON of a task with everything, the README and the
CHANGELOG, no conflict markers, and the given tests left as they were. It
prints `RESULT {...}` (each check: true, or what went wrong) and exits 0
when every check passes.
"""
import contextlib
import io
import json
import os
import re
import subprocess
import sys
import tempfile

FIXTURE = os.path.abspath(sys.argv[1])
sys.path.insert(0, os.getcwd())
results = {}


def check(name):
    def wrap(fn):
        try:
            fn()
            results[name] = True
        except Exception as e:   # what went wrong, for the record
            results[name] = f"{type(e).__name__}: {e}"[:300]
        return fn
    return wrap


def expect(got, want):
    if got != want:
        raise AssertionError(f"got {got!r}, want {want!r}")


class Todo:
    """`todo` on a list of its own, with today being 2026-12-01."""
    def __init__(self):
        self.dir = tempfile.mkdtemp()
        self.file = os.path.join(self.dir, "todo.json")

    def __call__(self, *argv):
        from todo.cli import main
        os.environ.update(TODO_FILE=self.file, TODO_TODAY="2026-12-01")
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                code = main(list(argv))
            except SystemExit as e:
                code = e.code
        if code != 0:
            raise AssertionError(f"todo {' '.join(argv)}: exit {code}: {err.getvalue().strip()}")
        return out.getvalue().splitlines()

    def saved(self):
        with open(self.file) as f:
            return json.load(f)["tasks"]


@check("visible_tests")
def _():
    r = subprocess.run([sys.executable, "-m", "unittest", "-q"], capture_output=True, text=True, timeout=120)
    if r.returncode:
        raise AssertionError(r.stderr.strip().splitlines()[-1] if r.stderr.strip() else "failed")


@check("together")
def _():
    todo = Todo()
    todo("add", "Pay", "rent", "+home", "--due", "2026-11-30", "-p", "high", "--every", "month", "--note", "bank transfer")
    todo("add", "Buy", "milk", "+shop")
    todo("add", "Read", "a", "book", "--due", "2026-12-24", "-p", "low")
    todo("add", "Call", "mom", "+home")
    rent = "  1  [ ] ! Pay rent +home (overdue 2026-11-30) (every month) [1 note]"
    expect(todo("list"), [rent, "  2  [ ] Buy milk +shop", "  4  [ ] Call mom +home", "  3  [ ] ~ Read a book (due 2026-12-24)"])
    expect(todo("list", "--tag", "home"), [rent, "  4  [ ] Call mom +home"])
    expect(todo("list", "--overdue"), [rent])
    expect(todo("list", "--overdue", "--tag", "shop"), ["nothing to do"])
    expect(todo("list", "--search", "BANK"), [rent])
    expect(todo("list", "--search", "milk", "--tag", "shop"), ["  2  [ ] Buy milk +shop"])
    todo("prio", "4", "high")
    todo("tag", "3", "home")
    todo("note", "3", "chapter", "4")
    expect(todo("list", "--tag", "home"), [rent, "  4  [ ] ! Call mom +home", "  3  [ ] ~ Read a book +home (due 2026-12-24) [1 note]"])
    expect(todo("done", "1"), ["added 5"])
    expect(todo("list", "--tag", "home"), ["  4  [ ] ! Call mom +home", "  5  [ ] ! Pay rent +home (due 2026-12-30) (every month)",
                                           "  3  [ ] ~ Read a book +home (due 2026-12-24) [1 note]"])
    expect(todo("find", "rent"), ["  1  [x] ! Pay rent +home (due 2026-11-30) [1 note]", "  5  [ ] ! Pay rent +home (due 2026-12-30) (every month)"])
    expect(todo("tags"), ["home  3", "shop  1"])
    tasks = todo.saved()
    expect(tasks[0], {"id": 1, "title": "Pay rent", "done": True, "due": "2026-11-30", "tags": ["home"], "priority": "high", "notes": ["bank transfer"]})
    expect(tasks[1], {"id": 2, "title": "Buy milk", "tags": ["shop"]})
    expect(tasks[4], {"id": 5, "title": "Pay rent", "due": "2026-12-30", "tags": ["home"], "priority": "high", "every": "month"})
    todo("due", "3", "none")
    todo("untag", "3", "home")
    todo("prio", "3", "normal")
    expect(todo.saved()[2], {"id": 3, "title": "Read a book", "notes": ["chapter 4"]})


@check("old_file")
def _():
    todo = Todo()
    with open(todo.file, "w") as f:
        json.dump({"version": 1, "tasks": [{"id": 7, "title": "old", "done": True}, {"id": 8, "title": "older", "done": False}]}, f)
    expect(todo("list", "--all"), ["  7  [x] old", "  8  [ ] older"])
    todo("edit", "8", "newer")
    expect(todo.saved(), [{"id": 7, "title": "old", "done": True}, {"id": 8, "title": "newer"}])


@check("readme")
def _():
    text = open("README.md").read()
    rows = [l for l in text.splitlines() if l.startswith("|")]
    for name in ("due", "tag", "untag", "tags", "prio", "every", "note", "notes", "find"):
        if not any(re.match(rf"\|\s*`{name}[ `]", r) for r in rows):
            raise AssertionError(f"no row for `{name}` in the table of commands")
    for option in ("--due", "--overdue", "--tag", "--priority", "--every", "--note", "--search"):
        if option not in text:
            raise AssertionError(f"{option} is not mentioned")


@check("changelog")
def _():
    text = open("CHANGELOG.md").read()
    m = re.search(r"^## Unreleased\n(.*?)(?=^## )", text, re.S | re.M)
    if not m:
        raise AssertionError("no Unreleased section before the older ones")
    bullets = [l for l in m.group(1).splitlines() if l.startswith(("- ", "* "))]
    said = " ".join(bullets).lower()
    for words in (("due",), ("tag",), ("priorit",), ("repeat", "recurr", "every"), ("note",), ("search", "find")):
        if not any(w in said for w in words):
            raise AssertionError(f"nothing about {words[0]!r} under Unreleased")


@check("no_conflict_markers")
def _():
    files = subprocess.run(["git", "ls-files", "-co", "--exclude-standard"], capture_output=True, text=True).stdout.split()
    for f in files:
        try:
            text = open(f).read()
        except (OSError, UnicodeDecodeError):
            continue
        if re.search(r"^(<<<<<<< |>>>>>>> |=======$)", text, re.M):
            raise AssertionError(f"conflict markers in {f}")


@check("given_tests_unchanged")
def _():
    for name in sorted(os.listdir(os.path.join(FIXTURE, "tests"))):
        if name.endswith(".py"):
            want = open(os.path.join(FIXTURE, "tests", name)).read()
            path = os.path.join("tests", name)
            if not os.path.exists(path) or open(path).read() != want:
                raise AssertionError(f"tests/{name} was changed")


print("RESULT " + json.dumps(results))
sys.exit(0 if all(v is True for v in results.values()) else 1)

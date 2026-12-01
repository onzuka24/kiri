"""The list on disk: a JSON file, todo.json in the current directory or the
file named by the environment variable TODO_FILE."""
import json
import os

from .model import Task


def path():
    return os.environ.get("TODO_FILE", "todo.json")


def load():
    try:
        with open(path()) as f:
            data = json.load(f)
    except FileNotFoundError:
        return []
    return [Task.from_dict(d) for d in data["tasks"]]


def save(tasks):
    """Write to a temporary file first, then rename it: the list is never
    left half written."""
    tmp = path() + ".tmp"
    with open(tmp, "w") as f:
        json.dump({"version": 1, "tasks": [t.to_dict() for t in tasks]}, f, indent=2)
        f.write("\n")
    os.replace(tmp, path())


def next_id(tasks):
    """Ids are not reused while the task with the highest one is there."""
    return max((t.id for t in tasks), default=0) + 1

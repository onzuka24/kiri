"""A task, and how it is kept in the JSON file."""
import datetime
from dataclasses import dataclass, field

LEVELS = ("high", "normal", "low")


@dataclass
class Task:
    id: int
    title: str
    done: bool = False
    due: datetime.date | None = None
    tags: list = field(default_factory=list)
    priority: str = "normal"
    notes: list = field(default_factory=list)
    every: str | None = None

    def to_dict(self):
        """The task as it is saved. A key whose value is the default is left
        out, so that the file stays small and older files stay readable."""
        d = {"id": self.id, "title": self.title}
        if self.done:
            d["done"] = True
        if self.due:
            d["due"] = self.due.isoformat()
        if self.tags:
            d["tags"] = sorted(self.tags)
        if self.priority != "normal":
            d["priority"] = self.priority
        if self.notes:
            d["notes"] = list(self.notes)
        if self.every:
            d["every"] = self.every
        return d

    @classmethod
    def from_dict(cls, d):
        due = d.get("due")
        return cls(id=d["id"], title=d["title"], done=d.get("done", False),
                   due=datetime.date.fromisoformat(due) if due else None,
                   tags=list(d.get("tags", [])), priority=d.get("priority", "normal"),
                   notes=list(d.get("notes", [])), every=d.get("every"))

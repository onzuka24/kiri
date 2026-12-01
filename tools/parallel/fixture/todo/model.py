"""A task, and how it is kept in the JSON file."""
from dataclasses import dataclass


@dataclass
class Task:
    id: int
    title: str
    done: bool = False

    def to_dict(self):
        """The task as it is saved. A key whose value is the default is left
        out, so that the file stays small and older files stay readable."""
        d = {"id": self.id, "title": self.title}
        if self.done:
            d["done"] = True
        return d

    @classmethod
    def from_dict(cls, d):
        return cls(id=d["id"], title=d["title"], done=d.get("done", False))

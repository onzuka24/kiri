"""What the tests share: each test runs `todo` on its own empty list, with
today being TODAY."""
import contextlib
import io
import json
import os
import tempfile
import unittest
from unittest import mock

from todo.cli import main

TODAY = "2026-12-01"


class TodoTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.file = os.path.join(tmp.name, "todo.json")
        env = mock.patch.dict(os.environ, {"TODO_FILE": self.file, "TODO_TODAY": TODAY})
        env.start()
        self.addCleanup(env.stop)

    def todo(self, *argv):
        """Run `todo ARGV...`: (exit status, what it printed, its errors)."""
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                code = main(list(argv))
            except SystemExit as e:
                code = e.code
        return code, out.getvalue(), err.getvalue()

    def ok(self, *argv):
        code, out, err = self.todo(*argv)
        self.assertEqual(code, 0, f"todo {' '.join(argv)}: {err}")
        return out

    def lines(self, *argv):
        return self.ok(*argv).splitlines()

    def fails(self, *argv):
        """Run a command that must fail; its errors."""
        code, _, err = self.todo(*argv)
        self.assertNotEqual(code, 0, f"todo {' '.join(argv)} did not fail")
        return err

    def saved(self):
        with open(self.file) as f:
            return json.load(f)["tasks"]

    def write(self, tasks):
        with open(self.file, "w") as f:
            json.dump({"version": 1, "tasks": tasks}, f)

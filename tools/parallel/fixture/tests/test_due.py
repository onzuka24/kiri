import os
from unittest import mock

from .helpers import TodoTest


class Due(TodoTest):
    def test_add_with_a_due_date(self):
        self.ok("add", "Pay rent", "--due", "2026-12-24")
        self.assertEqual(self.lines("list"), ["  1  [ ] Pay rent (due 2026-12-24)"])

    def test_overdue(self):
        self.ok("add", "a", "--due", "2026-11-30")
        self.ok("add", "b", "--due", "2026-12-01")
        self.ok("add", "c")
        self.assertEqual(self.lines("list"), ["  1  [ ] a (overdue 2026-11-30)", "  2  [ ] b (due 2026-12-01)", "  3  [ ] c"])
        self.assertEqual(self.lines("list", "--overdue"), ["  1  [ ] a (overdue 2026-11-30)"])

    def test_a_done_task_is_not_overdue(self):
        self.ok("add", "a", "--due", "2026-11-30")
        self.ok("done", "1")
        self.assertEqual(self.lines("list", "--all"), ["  1  [x] a (due 2026-11-30)"])
        self.assertEqual(self.lines("list", "--overdue"), ["nothing to do"])

    def test_today_comes_from_the_environment(self):
        self.ok("add", "a", "--due", "2026-12-24")
        with mock.patch.dict(os.environ, {"TODO_TODAY": "2026-12-25"}):
            self.assertEqual(self.lines("list"), ["  1  [ ] a (overdue 2026-12-24)"])

    def test_due_command(self):
        self.ok("add", "a")
        self.ok("due", "1", "2027-01-02")
        self.assertEqual(self.lines("list"), ["  1  [ ] a (due 2027-01-02)"])
        self.ok("due", "1", "none")
        self.assertEqual(self.lines("list"), ["  1  [ ] a"])

    def test_bad_dates(self):
        self.assertIn("bad date: tomorrow", self.fails("add", "a", "--due", "tomorrow"))
        self.assertIn("bad date: 2026-02-30", self.fails("add", "a", "--due", "2026-02-30"))
        self.assertEqual(self.lines("list"), ["nothing to do"])
        self.ok("add", "a")
        self.assertIn("bad date: 12/24", self.fails("due", "1", "12/24"))

    def test_file(self):
        self.ok("add", "a", "--due", "2026-12-24")
        self.ok("add", "b")
        self.assertEqual(self.saved(), [{"id": 1, "title": "a", "due": "2026-12-24"}, {"id": 2, "title": "b"}])

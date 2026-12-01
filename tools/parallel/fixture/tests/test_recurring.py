from .helpers import TodoTest


class Recurring(TodoTest):
    def test_done_brings_the_next_one(self):
        self.ok("add", "Water plants", "--due", "2026-12-01", "--every", "week")
        self.assertEqual(self.lines("list"), ["  1  [ ] Water plants (due 2026-12-01) (every week)"])
        self.assertEqual(self.lines("done", "1"), ["added 2"])
        self.assertEqual(self.lines("list", "--all"), ["  1  [x] Water plants (due 2026-12-01)", "  2  [ ] Water plants (due 2026-12-08) (every week)"])

    def test_periods(self):
        self.ok("add", "a", "--due", "2026-12-31", "--every", "day")
        self.ok("add", "b", "--due", "2026-01-31", "--every", "month")
        self.ok("add", "c", "--due", "2026-12-15", "--every", "month")
        for id in ("1", "2", "3"):
            self.ok("done", id)
        self.assertEqual(self.lines("list"), [
            "  4  [ ] a (due 2027-01-01) (every day)",
            "  5  [ ] b (overdue 2026-02-28) (every month)",
            "  6  [ ] c (due 2027-01-15) (every month)",
        ])

    def test_due_today_when_no_date(self):
        self.ok("add", "a", "--every", "day")
        self.assertEqual(self.lines("list"), ["  1  [ ] a (due 2026-12-01) (every day)"])

    def test_every_command(self):
        self.ok("add", "a")
        self.ok("every", "1", "month")
        self.assertEqual(self.lines("list"), ["  1  [ ] a (due 2026-12-01) (every month)"])
        self.ok("every", "1", "none")
        self.assertEqual(self.lines("list"), ["  1  [ ] a (due 2026-12-01)"])
        self.assertEqual(self.lines("done", "1"), [])
        self.fails("every", "1", "year")

    def test_file(self):
        self.ok("add", "a", "--every", "week")
        self.ok("add", "b")
        self.assertEqual(self.saved(), [{"id": 1, "title": "a", "due": "2026-12-01", "every": "week"}, {"id": 2, "title": "b"}])

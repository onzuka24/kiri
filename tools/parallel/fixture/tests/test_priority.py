from .helpers import TodoTest


class Priority(TodoTest):
    def test_marks(self):
        self.ok("add", "a", "--priority", "high")
        self.ok("add", "b")
        self.ok("add", "c", "-p", "low")
        self.assertEqual(self.lines("list"), ["  1  [ ] ! a", "  2  [ ] b", "  3  [ ] ~ c"])

    def test_order(self):
        self.ok("add", "a", "-p", "low")
        self.ok("add", "b")
        self.ok("add", "c", "-p", "high")
        self.ok("add", "d", "-p", "high")
        self.assertEqual(self.lines("list"), ["  3  [ ] ! c", "  4  [ ] ! d", "  2  [ ] b", "  1  [ ] ~ a"])

    def test_prio_command(self):
        self.ok("add", "a")
        self.ok("add", "b")
        self.ok("prio", "2", "high")
        self.assertEqual(self.lines("list"), ["  2  [ ] ! b", "  1  [ ] a"])
        self.ok("prio", "2", "normal")
        self.assertEqual(self.lines("list"), ["  1  [ ] a", "  2  [ ] b"])

    def test_bad_levels(self):
        self.fails("add", "a", "-p", "urgent")
        self.ok("add", "a")
        self.fails("prio", "1", "urgent")

    def test_file(self):
        self.ok("add", "a", "-p", "high")
        self.ok("add", "b")
        self.ok("add", "c", "-p", "low")
        self.assertEqual(self.saved(), [
            {"id": 1, "title": "a", "priority": "high"},
            {"id": 2, "title": "b"},
            {"id": 3, "title": "c", "priority": "low"},
        ])

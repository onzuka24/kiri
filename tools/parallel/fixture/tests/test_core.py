from .helpers import TodoTest


class Core(TodoTest):
    def test_add_and_list(self):
        self.assertEqual(self.ok("add", "Buy", "milk"), "added 1\n")
        self.ok("add", "Pay rent")
        self.assertEqual(self.lines("list"), ["  1  [ ] Buy milk", "  2  [ ] Pay rent"])

    def test_nothing_to_do(self):
        self.assertEqual(self.lines("list"), ["nothing to do"])

    def test_done_reopen_all(self):
        self.ok("add", "a")
        self.ok("add", "b")
        self.ok("done", "1")
        self.assertEqual(self.lines("list"), ["  2  [ ] b"])
        self.assertEqual(self.lines("list", "--all"), ["  1  [x] a", "  2  [ ] b"])
        self.ok("reopen", "1")
        self.assertEqual(self.lines("list"), ["  1  [ ] a", "  2  [ ] b"])

    def test_edit_and_rm(self):
        self.ok("add", "a")
        self.ok("add", "b")
        self.ok("edit", "1", "new", "title")
        self.ok("rm", "2")
        self.assertEqual(self.lines("list"), ["  1  [ ] new title"])

    def test_ids(self):
        self.ok("add", "a")
        self.ok("add", "b")
        self.ok("rm", "1")
        self.assertEqual(self.ok("add", "c"), "added 3\n")

    def test_errors(self):
        self.assertIn("no task 9", self.fails("done", "9"))
        self.assertIn("a task needs a title", self.fails("add", " "))
        self.assertEqual(self.lines("list"), ["nothing to do"])

    def test_file(self):
        self.ok("add", "a")
        self.ok("add", "b")
        self.ok("done", "2")
        self.assertEqual(self.saved(), [{"id": 1, "title": "a"}, {"id": 2, "title": "b", "done": True}])

    def test_old_file(self):
        self.write([{"id": 4, "title": "old", "done": False}, {"id": 5, "title": "older", "done": True}])
        self.assertEqual(self.lines("list", "--all"), ["  4  [ ] old", "  5  [x] older"])

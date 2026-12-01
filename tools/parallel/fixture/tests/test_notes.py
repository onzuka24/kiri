from .helpers import TodoTest


class Notes(TodoTest):
    def test_add_with_a_note(self):
        self.ok("add", "Pay rent", "--note", "by bank transfer")
        self.assertEqual(self.lines("list"), ["  1  [ ] Pay rent [1 note]"])
        self.assertEqual(self.lines("notes", "1"), ["1. by bank transfer"])

    def test_note_and_notes(self):
        self.ok("add", "a")
        self.assertEqual(self.lines("notes", "1"), ["no notes"])
        self.ok("note", "1", "first", "one")
        self.ok("note", "1", "second")
        self.assertEqual(self.lines("notes", "1"), ["1. first one", "2. second"])
        self.assertEqual(self.lines("list"), ["  1  [ ] a [2 notes]"])

    def test_errors(self):
        self.ok("add", "a")
        self.assertIn("a note needs some text", self.fails("note", "1", " "))
        self.assertIn("no task 2", self.fails("note", "2", "x"))
        self.assertIn("no task 2", self.fails("notes", "2"))

    def test_file(self):
        self.ok("add", "a", "--note", "x")
        self.ok("note", "1", "y")
        self.ok("add", "b")
        self.assertEqual(self.saved(), [{"id": 1, "title": "a", "notes": ["x", "y"]}, {"id": 2, "title": "b"}])

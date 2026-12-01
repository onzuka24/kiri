from .helpers import TodoTest


class Search(TodoTest):
    def setUp(self):
        super().setUp()
        self.ok("add", "Buy milk")
        self.ok("add", "Pay rent")
        self.ok("add", "Buy bread")
        self.ok("done", "3")

    def test_list_search(self):
        self.assertEqual(self.lines("list", "--search", "BUY"), ["  1  [ ] Buy milk"])
        self.assertEqual(self.lines("list", "--all", "--search", "buy"), ["  1  [ ] Buy milk", "  3  [x] Buy bread"])
        self.assertEqual(self.lines("list", "--search", "nothing"), ["nothing to do"])

    def test_find(self):
        self.assertEqual(self.lines("find", "buy"), ["  1  [ ] Buy milk", "  3  [x] Buy bread"])
        self.assertEqual(self.lines("find", "pay", "RENT"), ["  2  [ ] Pay rent"])
        self.assertEqual(self.lines("find", "milk", "rent"), ["nothing to do"])

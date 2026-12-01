from .helpers import TodoTest


class Tags(TodoTest):
    def test_add_with_tags(self):
        self.ok("add", "Buy", "milk", "+shop", "+Home")
        self.assertEqual(self.lines("list"), ["  1  [ ] Buy milk +home +shop"])

    def test_list_one_tag(self):
        self.ok("add", "a", "+home")
        self.ok("add", "b", "+shop")
        self.ok("add", "c", "+home", "+shop")
        self.assertEqual(self.lines("list", "--tag", "home"), ["  1  [ ] a +home", "  3  [ ] c +home +shop"])
        self.assertEqual(self.lines("list", "--tag", "+shop"), ["  2  [ ] b +shop", "  3  [ ] c +home +shop"])

    def test_tag_and_untag(self):
        self.ok("add", "a")
        self.ok("tag", "1", "y", "+x")
        self.assertEqual(self.lines("list"), ["  1  [ ] a +x +y"])
        self.ok("untag", "1", "x", "not-there")
        self.assertEqual(self.lines("list"), ["  1  [ ] a +y"])

    def test_tags_command(self):
        self.assertEqual(self.lines("tags"), ["no tags"])
        self.ok("add", "a", "+home")
        self.ok("add", "b", "+shop", "+home")
        self.ok("add", "c", "+work")
        self.ok("done", "3")
        self.assertEqual(self.lines("tags"), ["home  2", "shop  1"])

    def test_bad_tags(self):
        self.assertIn("bad tag: +no!", self.fails("add", "a", "+no!"))
        self.assertEqual(self.lines("list"), ["nothing to do"])

    def test_file(self):
        self.ok("add", "a", "+b", "+a")
        self.ok("add", "c")
        self.assertEqual(self.saved(), [{"id": 1, "title": "a", "tags": ["a", "b"]}, {"id": 2, "title": "c"}])

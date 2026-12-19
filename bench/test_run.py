"""Label matching in run.py. Run: python3 bench/test_run.py"""

import unittest

import run


def group(*members, removable=5, tier="exact"):
    return {
        "tier": tier,
        "removable": removable,
        "members": [{"path": path, "name": name, "start": start, "end": start + size - 1} for path, name, start, size in members],
    }


LABELS = [
    ("koel", "act", "functions", [["a.php", "handle", 10], ["b.php", "handle", 10], ["c.php", "handle", 10]], ""),
    ("koel", "not", "statements", [["a.php", "handle", 4], ["b.php", "handle", 4]], ""),
]


class Labels(unittest.TestCase):
    def label(self, *members):
        found = run.find_label(group(*members), LABELS)
        return found and found[1]

    def test_a_label_survives_moved_lines_and_a_lost_copy(self):
        self.assertEqual(self.label(("a.php", "handle", 90, 10), ("c.php", "handle", 7, 10)), "act")

    def test_size_tells_groups_in_the_same_functions_apart(self):
        self.assertEqual(self.label(("a.php", "handle", 1, 4), ("b.php", "handle", 1, 4)), "not")

    def test_one_shared_copy_is_not_enough(self):
        self.assertIsNone(self.label(("a.php", "handle", 1, 10), ("z.php", "handle", 1, 10)))

    def test_a_much_larger_group_needs_more_than_two_shared_copies(self):
        others = [(f"{n}.php", "handle", 1, 10) for n in range(8)]
        also = [(f"{n}.php", "handle", 1, 10) for n in range(20, 28)]
        wide = [("koel", "act", "functions", [[path, name, size] for path, name, _, size in others], "")]
        self.assertIsNone(run.find_label(group(*others[:2], *also), wide))

    def test_the_top_leaves_out_groups_that_save_nothing(self):
        groups = [group(removable=0), group(removable=3), group(removable=0, tier="related")]
        self.assertEqual(run.listed(groups), groups[1:])

    def test_precision_is_a_range_while_groups_are_unread(self):
        self.assertEqual(run.precision({"act": 3, "not": 7}), "30%")
        self.assertEqual(run.precision({"act": 1, "not": 1, "unread": 2}), "25-75%")
        self.assertEqual(run.precision({}), "-")


if __name__ == "__main__":
    unittest.main()

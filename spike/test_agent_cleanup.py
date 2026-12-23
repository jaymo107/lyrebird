"""The cleanup run's own logic: scoring, reading the review, finding the transcript and the bar. No network, no claude.
Run: python3 spike/test_agent_cleanup.py"""

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import agent_cleanup as cleanup


def runs(safe, tokens=100):
    return [{"safe_removed": value, "tokens": {"total": tokens}} for value in safe]


class Logic(unittest.TestCase):
    def test_a_broken_or_growing_patch_scores_nothing(self):
        for net, broke, expected in [(-5, False, 5), (-5, True, 0), (3, False, 0), (0, False, 0)]:
            with self.subTest(net=net, broke=broke):
                self.assertEqual(cleanup.score(net, broke), expected)

    def test_the_review_is_read_from_fenced_or_bare_json_and_nothing_else_is(self):
        changes = [{"files": ["a"], "accept": True}]
        for text in ['{"changes": [{"files": ["a"], "accept": true}]}', 'Here:\n```json\n{"changes": [{"files": ["a"], "accept": true}]}\n```']:
            with self.subTest(text=text):
                self.assertEqual(cleanup.parse_review(text), changes)
        for text in ["no json", '{"other": 1}']:
            with self.subTest(text=text), self.assertRaises((ValueError, KeyError)):
                cleanup.parse_review(text)

    def test_the_transcript_folder_name_has_every_other_character_dashed(self):
        self.assertEqual(
            cleanup.encode("/private/tmp/claude-501/lyrebird-ticket16/runs/runs/calendar-entry-start.A.1"),
            "-private-tmp-claude-501-lyrebird-ticket16-runs-runs-calendar-entry-start-A-1",
        )

    def test_the_bar(self):
        cases = {
            "pass": (runs([10, 12, 11]), runs([2, 3, 4]), "PASS"),
            "ratio": (runs([10, 12, 11]), runs([6, 7, 8]), "FAIL: T under twice N"),
            "overlap": (runs([30, 3, 30]), runs([2, 3, 4]), "FAIL: T and N overlap"),
            "tokens": (runs([10, 12, 11], tokens=200), runs([2, 3, 4]), "FAIL: T used more tokens"),
            "few": (runs([10, 12]), runs([2, 3, 4]), "too few repeats"),
        }
        for name, (arm_t, arm_n, expected) in cases.items():
            with self.subTest(name):
                self.assertEqual(cleanup.bar({"T": arm_t, "N": arm_n}), expected)


if __name__ == "__main__":
    unittest.main()

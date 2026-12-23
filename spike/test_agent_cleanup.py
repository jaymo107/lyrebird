"""The cleanup run's own logic: scoring, reading the review, finding the transcript and the bar. No network, no claude.
Run: python3 spike/test_agent_cleanup.py"""

import os
import sys
import tempfile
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

    def test_follow_ups_stop_when_a_reply_changes_nothing_or_the_money_is_spent(self):
        cases = {
            "unchanged after the second": (["a", "ab", "ab", "abc"], [0.5] * 5, 3),
            "all three sent": (["a", "ab", "abc", "abcd"], [0.5] * 5, 4),
            "nothing at first still asks once": (["", ""], [0.5] * 5, 2),
            "budget spent": (["a", "ab", "abc", "abcd"], [2.0, 1.5, 0.5, 0.5], 2),
        }
        for name, (patches, costs, calls) in cases.items():
            with self.subTest(name):
                sent, patches_left = [], list(patches)

                def ask(prompt, resume, budget):
                    sent.append((prompt, resume, budget))
                    cost = costs[len(sent) - 1]
                    return {"session": f"s{len(sent)}", "cost": cost, "seconds": 1, "turns": 2, "ok": True, "denied": 0,
                            "lyrebird_calls": [], "summary": f"r{len(sent)}",
                            "tokens": {"input": 1, "output": 1, "cache_read": 1, "cache_creation": 1, "total": 4}}

                merged = cleanup.converse("go", ask, lambda: patches_left.pop(0), 3.0)
                self.assertEqual(len(sent), calls)
                self.assertEqual([s[0] for s in sent], ["go"] + [cleanup.FOLLOW_UP] * (calls - 1))
                self.assertEqual([s[1] for s in sent], [None] + [f"s{i}" for i in range(1, calls)])
                self.assertAlmostEqual(merged["cost"], sum(costs[:calls]))
                self.assertEqual(merged["turns"], 2 * calls)
                self.assertEqual(merged["tokens"]["total"], 4 * calls)
                self.assertEqual(merged["sessions"], [f"s{i}" for i in range(1, calls + 1)])
                self.assertEqual(merged["summary"], f"r{calls}")
                spent = 0
                for prompt, resume, budget in sent:
                    self.assertAlmostEqual(budget, 3.0 - spent)
                    spent += costs[sent.index((prompt, resume, budget))]

    def test_only_the_tool_arm_is_given_scan_and_unused_output_in_that_order(self):
        with tempfile.TemporaryDirectory() as folder:
            fake = os.path.join(folder, "lyrebird")
            with open(fake, "w") as file:
                file.write('#!/bin/sh\necho "output of $1"\n')
            os.chmod(fake, 0o755)
            report = cleanup.tool_report(folder, folder)
        self.assertEqual(report, "$ lyrebird scan app\noutput of scan\n\n$ lyrebird unused app\noutput of unused\n")
        tool_prompt = cleanup.build_prompt("T", report)
        self.assertTrue(tool_prompt.startswith(cleanup.PROMPT))
        self.assertLess(tool_prompt.index("output of scan"), tool_prompt.index("output of unused"))
        self.assertIn("lyrebird unused app", cleanup.TOOL_NOTE)
        self.assertEqual(cleanup.build_prompt("N", ""), cleanup.PROMPT)

    def test_the_agents_own_unused_call_counts_as_tool_output(self):
        for command, expected in [("lyrebird unused app", True), ("cd x && lyrebird unused app", True), ("grep unused app", False)]:
            with self.subTest(command=command):
                self.assertEqual(bool(cleanup.reuse.USES_TOOL.search(command)), expected)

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

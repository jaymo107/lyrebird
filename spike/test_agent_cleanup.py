"""The cleanup run's own logic: scoring, reading the review, finding the transcript and the bar. No network, no claude.
Run: python3 spike/test_agent_cleanup.py"""

import contextlib
import io
import json
import os
import re
import shutil
import stat
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import agent_cleanup as cleanup


def runs(safe, tokens=100):
    return [{"accepted_safe": value, "tokens": {"total": tokens}} for value in safe]


def fake_claude(folder):
    result = {"type": "result", "subtype": "success", "session_id": "s", "total_cost_usd": 0.1, "result": "done",
              "permission_denials": [{"tool_name": "Bash", "tool_input": {"command": "php -r x"}}]}
    with open(os.path.join(folder, "result.json"), "w") as file:
        json.dump(result, file)
    path = os.path.join(folder, "claude")
    with open(path, "w") as file:
        file.write(f'#!/bin/sh\nprintf "%s\\n" "$@" > "$0.argv"\ncat > "$0.stdin"\ncat {folder}/result.json\n')
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)
    return path


def ask_as(arm, folder, report="REPORT"):
    env = {**os.environ, "PATH": folder + os.pathsep + os.environ["PATH"]}
    result = cleanup.claude(cleanup.build_prompt(arm, report), folder, env, arm, os.path.join(folder, "out"), None, 1.5)
    argv = open(os.path.join(folder, "claude.argv")).read().splitlines()
    return result, argv, open(os.path.join(folder, "claude.stdin")).read()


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
                    return {"session": f"s{len(sent)}", "cost": cost, "seconds": 1, "turns": 2, "ok": True, "denied": 0, "denied_commands": [],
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

    def test_clone_and_review_folders_are_random_letters_that_name_neither_tool_nor_arm(self):
        names = {cleanup.neutral_folder() for _ in range(5)}
        self.assertEqual(len(names), 5)
        for name in names:
            self.assertRegex(os.path.basename(name), r"^[a-z]{12}$")
            self.assertEqual(os.path.dirname(name), os.path.dirname(cleanup.BASE))
        self.assertNotIn("lyrebird", "".join(names))

    def test_both_arms_get_the_same_run_budget_by_default(self):
        options = cleanup.make_parser().parse_args(["run", "--budget-usd", "9"])
        self.assertEqual(options.run_budget_usd, 1.5)
        self.assertEqual(cleanup.RUN_BUDGET, 1.5)

    def test_the_arms_differ_only_in_the_tool_note_and_the_lyrebird_permission(self):
        with tempfile.TemporaryDirectory() as folder:
            fake_claude(folder)
            (_, argv_n, stdin_n), (_, argv_t, stdin_t) = ask_as("N", folder), ask_as("T", folder)
        self.assertEqual(stdin_t, stdin_n + cleanup.TOOL_NOTE + "REPORT")
        extra = argv_t.index("Bash(lyrebird *)")
        self.assertEqual(argv_t[:extra - 1] + argv_t[extra + 1:], argv_n)
        self.assertNotIn("Bash(lyrebird *)", argv_n)
        self.assertIn("1.50", argv_n)

    def test_only_single_read_only_commands_are_allowed_in_both_arms(self):
        allowed = set(cleanup.BASH)
        self.assertTrue({"grep *", "find *", "wc *", "sed -n *", "php -l *", "git rm *"} <= allowed)
        self.assertFalse({"for *", "while *", "done", "do grep *", "php *", "php -r *"} & allowed)
        self.assertIn("find *-exec*", cleanup.BASH_DENIED)

    def test_the_clone_keeps_the_files_but_no_trace_of_where_it_came_from(self):
        with tempfile.TemporaryDirectory() as folder:
            source = os.path.join(folder, "lyrebird-bench-source")
            os.makedirs(os.path.join(source, "app"))
            open(os.path.join(source, "app", "a.php"), "w").write("<?php\n")
            for command in (["init", "-q"], ["add", "-A"], ["-c", "user.name=x", "-c", "user.email=x@example.invalid", "commit", "-qm", "m"]):
                cleanup.reuse.run(["git", *command], cwd=source)
            clone = os.path.join(folder, "abc")
            cleanup.prepare_clone(source, clone)
            self.assertTrue(os.path.isfile(os.path.join(clone, "app", "a.php")))
            leftovers = [os.path.join(root, name) for root, _, names in os.walk(os.path.join(clone, ".git")) for name in names]
            for path in leftovers:
                self.assertNotIn(b"lyrebird-bench", open(path, "rb").read(), path)

    def test_the_binary_sits_in_a_neutral_folder_and_the_agents_environment_names_neither_tool_nor_arm(self):
        with tempfile.TemporaryDirectory() as folder:
            source = os.path.join(folder, "lyrebird")
            open(source, "w").write("x")
            os.environ["LYREBIRD_BIN"] = source
            try:
                bindir = cleanup.prepare_binary()
                self.assertRegex(os.path.basename(bindir), r"^[a-z]{12}$")
                self.assertTrue(os.path.isfile(os.path.join(bindir, "lyrebird")))
                shutil.rmtree(bindir)
                env = cleanup.tool_env(bindir, "/tmp/qqq")
            finally:
                del os.environ["LYREBIRD_BIN"]
        self.assertEqual(env["PWD"], "/tmp/qqq")
        self.assertTrue(env["PATH"].startswith(bindir + os.pathsep))
        self.assertNotIn("OLDPWD", env)
        self.assertEqual([key for key in env if key.startswith("LYREBIRD_")], [])

    def test_every_denied_command_is_recorded_and_reported_per_arm(self):
        with tempfile.TemporaryDirectory() as folder:
            fake_claude(folder)
            result, _, _ = ask_as("N", folder)
        self.assertEqual(result["denied_commands"], ["php -r x"])
        self.assertEqual(result["denied"], 1)
        merged = cleanup.merge([result, result])
        self.assertEqual(merged["denied_commands"], ["php -r x", "php -r x"])
        self.assertEqual(cleanup.denial_lines("N", [{"name": "koel.N.1", "denied_commands": ["php -r x"]}]), ["N denied koel.N.1: php -r x"])

    def test_the_report_leads_with_lines_the_reviewer_accepted_and_also_gives_net_lines(self):
        rows = [
            {"name": "koel.N.1", "app": "koel", "arm": "N", "net": 40, "safe_removed": 40, "accepted_safe": 3, "accepted": 1,
             "changes": [{}, {}], "cost": 1, "tokens": {"total": 1000}, "tool_chars": 0, "leaked": [], "transcript_found": True,
             "outside_lines": 0, "broke": False, "denied_commands": ["php -r x"], "accepted_lines": 3},
            {"name": "koel.T.1", "app": "koel", "arm": "T", "net": 148, "safe_removed": 148, "accepted_safe": 105, "accepted": 8,
             "changes": [{}] * 9, "cost": 1, "tokens": {"total": 1000}, "tool_chars": 500, "leaked": [], "transcript_found": True,
             "outside_lines": 0, "broke": False, "denied_commands": [], "accepted_lines": 105},
        ]
        with tempfile.TemporaryDirectory() as folder:
            for row in rows:
                os.makedirs(os.path.join(folder, row["name"]))
                json.dump(row, open(os.path.join(folder, row["name"], "summary.json"), "w"))
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                cleanup.command_report(type("O", (), {"results": folder})())
        text = out.getvalue()
        header = text.splitlines()[1].split()
        self.assertEqual(header[:4], ["arm", "n", "acc", "safe"])
        self.assertIn("net", header)
        self.assertIn("headline: lines accepted by the reviewer, nothing broken", text)
        self.assertIn("N denied koel.N.1: php -r x", text)
        self.assertIn("T accepted lines per 1000 tool chars: 210.00", text)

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

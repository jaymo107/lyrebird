"""The yield run's own logic: what it counts, what it deletes and what a container is given. Needs git, not Docker.
Run: python3 bench/test_yield.py"""

import importlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
SPIKE = HERE.parent / "spike"
sys.path[:0] = [str(HERE), str(SPIKE)]

import delete_unused

yields = importlib.import_module("yield")


class Folder(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

    def write(self, path, text):
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)
        return target


PATCH = """diff --git a/app/gone.php b/app/gone.php
--- a/app/gone.php
+++ b/app/gone.php
@@ -1,3 +1,2 @@
 one
 two
-three
"""


class Git(Folder):
    def setUp(self):
        super().setUp()
        self.tree, self.git_dir, self.marker = self.root / "tree", self.root / "tree.git", self.root / "ran"
        self.write("tree/app/kept.php", "one\ntwo\n")
        self.write("tree/app/gone.php", "one\ntwo\nthree\n")
        self.write("tree/.gitignore", "/vendor\n")
        yields.commit(self.git_dir, self.tree)
        hook = self.write("hook.sh", f"#!/bin/sh\ntouch {self.marker}\n")
        hook.chmod(0o755)
        self.write("tree/.git/config", f"[core]\n\tfsmonitor = {hook}\n")

    def test_net_lines_count_new_and_deleted_files_but_not_vendor(self):
        self.write("tree/app/kept.php", "one\n")
        self.write("tree/app/new.php", "one\ntwo\nthree\nfour\n")
        self.write("tree/vendor/package.php", "one\n")
        (self.tree / "app/gone.php").unlink()
        self.assertEqual(yields.net_lines(self.git_dir, self.tree), -1 - 3 + 4)

    def test_a_git_folder_inside_the_work_folder_is_never_read(self):
        yields.net_lines(self.git_dir, self.tree)
        self.assertFalse(self.marker.exists())

    def test_trait_moves_use_the_git_folder_they_are_given_and_skip_a_method_moved_once(self):
        for name in ("A", "B"):
            self.write(f"tree/app/{name}.php", f"<?php\nclass {name}\n{{\n    public function go()\n    {{\n    }}\n}}\n")
        members = [{"path": f"{name}.php", "name": "go", "start": 4, "end": 6} for name in "AB"]
        group = {"trait_classes": 2, "removable": 3, "members": members}
        report = json.dumps({"groups": [group, group]})
        binary = self.write("lyrebird", f"#!/bin/sh\ncat <<'END'\n{report}\nEND\n")
        binary.chmod(0o755)
        done = subprocess.run(
            [sys.executable, SPIKE / "apply_traits.py", binary, self.tree / "app", f"--git-dir={self.git_dir}",
             f"--work-tree={self.tree}", "--trace=/app/reached"],
            capture_output=True, text=True, check=True,
        )
        self.assertIn("1 traits, 1 methods", done.stdout)
        self.assertIn("1 skipped", done.stdout)
        self.assertIn("'/app/reached'", (self.tree / "app/Concerns/SharesGo.php").read_text())
        self.assertFalse(self.marker.exists())

    def test_a_patch_is_applied_and_counted_and_one_that_does_not_apply_stops_the_run(self):
        project = {"patch": self.write("agent.diff", PATCH)}
        self.assertEqual(yields.change_patch("lyrebird", self.git_dir, self.tree, project), ("agent patch", None))
        self.assertEqual(yields.net_lines(self.git_dir, self.tree), -1)
        self.assertEqual((self.tree / "app/gone.php").read_text(), "one\ntwo\n")
        with self.assertRaises(yields.run.CannotRun):
            yields.change_patch("lyrebird", self.git_dir, self.tree, project)


JUNIT = """<?xml version="1.0"?><testsuites><testsuite name="all">
<testcase classname="A" name="passes"/>
<testcase classname="A" name="breaks">{broken}</testcase>
<testcase classname="A" name="old"><failure>boom</failure></testcase>
{extra}</testsuite></testsuites>"""


class Junit(Folder):
    def passed(self, broken="", extra='<testcase classname="A" name="vanishes"/>'):
        return yields.read_junit(self.write("junit.xml", JUNIT.format(broken=broken, extra=extra)))

    def test_only_what_passed_before_and_no_longer_does_is_new(self):
        changed = self.passed(broken="<error>boom</error>", extra="")
        self.assertEqual(yields.new_failures(self.passed(), changed), ["A::breaks", "A::vanishes"])

    def test_a_missing_unreadable_or_linked_file_is_no_result(self):
        cut_off = self.write("cut.xml", "<testsuites><testcase")
        real = self.write("real.xml", JUNIT.format(broken="", extra=""))
        (self.root / "link.xml").symlink_to(real)
        for name in ("absent.xml", cut_off.name, "link.xml"):
            with self.subTest(name):
                self.assertIsNone(yields.read_junit(self.root / name))

    def test_no_result_for_the_changed_copy_fails_every_test_that_passed(self):
        self.assertEqual(len(yields.new_failures(self.passed(), None)), 3)

    def test_a_leftover_result_is_never_read(self):
        self.write("junit.xml", JUNIT.format(broken="", extra=""))
        self.assertIsNone(yields.result(self.root, "true {out}", "junit.xml", yields.read_junit, lambda *_: None))


class Phpstan(Folder):
    def errors(self, *messages):
        found = [{"message": message, "line": line} for message, line in messages]
        report = {"files": {"/app/a.php": {"messages": found}}, "errors": []}
        return yields.read_phpstan(self.write("phpstan.json", json.dumps(report)))

    def test_a_moved_line_is_not_a_new_error_but_a_second_copy_is(self):
        before = self.errors(("Unknown thing.", 4))
        self.assertEqual(yields.new_errors(before, self.errors(("Unknown thing.", 40))), Counter())
        twice = self.errors(("Unknown thing.", 4), ("Unknown thing.", 9))
        self.assertEqual(sum(yields.new_errors(before, twice).values()), 1)


SOURCE = """<?php

class A
{
    public function kept()
    {
    }

    /**
     * Gone.
     */
    #[Deprecated]
    public function gone()
    {
    }

    // Also gone.
    #[Pure(
        'x',
    )]
    public function last()
    {
    }
}
"""


class Delete(Folder):
    def test_methods_go_with_their_comments_and_attributes_and_classes_stay(self):
        self.write("a.php", SOURCE)
        items = [
            {"name": "class A", "path": "a.php", "start": 3, "end": 24, "outside": False},
            {"name": "A::gone", "path": "a.php", "start": 12, "end": 15, "outside": False},
            {"name": "A::last", "path": "a.php", "start": 21, "end": 23, "outside": False},
            {"name": "A::kept", "path": "a.php", "start": 5, "end": 7, "outside": True},
        ]
        self.assertEqual(delete_unused.delete(self.root, items), (2, 2))
        self.assertEqual(
            (self.root / "a.php").read_text(),
            "<?php\n\nclass A\n{\n    public function kept()\n    {\n    }\n}\n",
        )


class Container(Folder):
    def test_only_the_work_folder_and_two_settings_reach_a_container(self):
        command = yields.container_command(self.root, "echo hi")
        given = lambda flag: [command[at + 1] for at, word in enumerate(command) if word == flag]
        self.assertEqual(given("-v"), [f"{self.root}:/app"])
        self.assertEqual(given("-e"), ["HOME=/tmp", "COMPOSER_HOME=/tmp/composer"])
        self.assertEqual(given("--network"), ["none"])
        self.assertEqual(given("--user"), [f"{os.getuid()}:{os.getgid()}"])
        self.assertFalse({"--env-file", "--env", "--mount", "--volume", "--privileged"} & set(command))

    def test_only_an_install_has_the_network(self):
        self.assertNotIn("--network", yields.container_command(self.root, "echo hi", network=True))


if __name__ == "__main__":
    unittest.main()

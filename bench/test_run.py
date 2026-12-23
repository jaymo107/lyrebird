"""The benchmark's own logic: labels, review files, known misses, tiers, the TypeScript planter and history replay.
Run: python3 bench/test_run.py"""

import json
import os
import subprocess
import sys
import tempfile
import unittest
import unittest.mock
from pathlib import Path

import run

SPIKE = Path(__file__).resolve().parent.parent / "spike"
sys.path.insert(0, str(SPIKE))

import history
import plant_ts


def group(*members, removable=5, tier="exact", kind="functions"):
    return {
        "tier": tier,
        "kind": kind,
        "removable": removable,
        "differs": "identical",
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

    def test_the_top_leaves_out_groups_kept_apart(self):
        groups = [group() | {"apart": "migration"}, group()]
        self.assertEqual(run.listed(groups), groups[1:])

    def test_template_groups_are_a_slice_of_their_own(self):
        code = [group((f"{n}.ts", "f", 1, 9), (f"{n}b.ts", "f", 1, 9)) for n in range(12)]
        markup = [group((f"{n}.vue", "<a>", 1, 9), (f"{n}b.vue", "<a>", 1, 9), kind="elements") for n in range(7)]
        self.assertEqual(run.top_groups(code + markup), code[:10])
        self.assertEqual(run.template_groups(code + markup), markup[:5])

    def test_value_only_functions_with_many_differences_are_picked_out(self):
        many = "differs: a|b; c|d; e|f"
        groups = [group() | {"similarity": 1, "differs": differs} for differs in (many, "differs: a|b; c|d", "identical")]
        groups.append(group(kind="statements") | {"similarity": 1, "differs": many})
        groups.append(group() | {"similarity": 0.8, "differs": "same lines 1-9, 11-20, 22-30 of the first copy"})
        groups.append(group(removable=0) | {"similarity": 1, "differs": many})
        self.assertEqual(run.many_valued(groups), groups[:1])

    def test_precision_is_a_range_while_groups_are_unread(self):
        self.assertEqual(run.precision({"act": 3, "not": 7}), "30%")
        self.assertEqual(run.precision({"act": 1, "not": 1, "unread": 2}), "25-75%")
        self.assertEqual(run.precision({}), "-")


class Review(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        for name in "abcdefgh":
            (self.root / f"{name}.php").write_text("\n".join(f"line {name} {n}" for n in range(1, 101)))
        self.labels = {"top": [list(label) for label in LABELS], "unused": []}
        self.known = group(("a.php", "handle", 1, 10), ("b.php", "handle", 1, 10), ("c.php", "handle", 1, 10))
        self.lost_a_copy = group(("a.php", "handle", 1, 10), ("c.php", "handle", 1, 10))
        self.new = group(("d.php", "save", 1, 60), ("e.php", "save", 1, 60), ("f.php", "save", 1, 60), ("g.php", "save", 1, 60))

    def review(self, groups, cap=40):
        items = run.unjudged("koel", groups, self.labels)
        return run.render_review(items, {"koel": self.root}, "THE RULE", cap)

    def test_only_unjudged_groups_are_listed(self):
        text, pending = self.review([self.known, self.lost_a_copy, self.new])
        self.assertEqual(len(pending), 1)
        self.assertNotIn("a.php", text)
        self.assertIn("d.php", text)

    def test_the_file_carries_the_rule_and_what_it_left_out(self):
        text, _ = self.review([self.new])
        self.assertIn("THE RULE", text)
        self.assertIn("4 copies", text)
        self.assertIn("20 more lines", text)
        self.assertIn("g.php", text)
        self.assertNotIn("line e 1\n", text)

    def test_a_batch_is_capped_and_says_how_many_remain(self):
        other = group(("g.php", "load", 1, 9), ("h.php", "load", 1, 9))
        text, pending = self.review([self.new, other], cap=1)
        self.assertEqual(len(pending), 1)
        self.assertIn("1 more", text)

    def test_unused_marks_are_listed_once(self):
        marked = group(("d.php", "A::gone", 1, 5), ("e.php", "B::gone", 1, 5))
        marked["members"][0]["unused"] = True
        items = run.unjudged("koel", [marked, marked], self.labels)
        self.assertEqual([item["type"] for item in items], ["top", "unused"])

    def test_a_mark_inside_a_vue_file_is_judged_by_its_component(self):
        (self.root / "Old").mkdir()
        for path in ["OldCard.vue", "Old/index.vue"]:
            (self.root / path).write_text("<template>\n  <p>hi</p>\n</template>\n")
        (self.root / "page.vue").write_text("<old-card />\nimport Old from './Old'\n")
        for path, component in [("OldCard.vue", "OldCard"), ("Old/index.vue", "Old")]:
            item = {"member": {"path": path, "name": "<p>", "start": 2, "end": 2}}
            text = "\n".join(run.render_unused(item, self.root))
            self.assertIn(f"inside the component `{component}`", text)
            self.assertIn("page.vue", text)

    def record(self, verdicts, pending):
        return run.record(verdicts, pending, self.labels)

    def test_a_recorded_verdict_is_found_again(self):
        _, pending = self.review([self.new])
        key = next(iter(pending))
        labels = self.record(f"{key}\tact\tSame job.\n", pending)
        self.assertEqual(run.find_label(self.new, labels["top"])[1], "act")
        self.labels = labels
        self.assertEqual(self.review([self.new])[1], {})

    def test_bad_verdicts_record_nothing(self):
        marked = group(("d.php", "A::gone", 1, 5), ("e.php", "B::gone", 1, 5))
        marked["members"][0]["unused"] = True
        _, pending = self.review([marked])
        top, unused = pending
        good, also_good = f"{top}\tact\tSame job.\n", f"{unused}\tright\tNamed once.\n"
        cases = {
            "unused verdict on a group": also_good + f"{top}\tright\twhy",
            "group verdict on an unused mark": good + f"{unused}\tact\twhy",
            "no reason": also_good + f"{top}\tact\t",
            "tab in the reason": also_good + f"{top}\tact\tone\ttwo",
            "same id twice": good + good,
            "unknown id": good + "0000000000\tact\twhy",
        }
        before = json.dumps(self.labels)
        for name, text in cases.items():
            with self.subTest(name), self.assertRaises(run.CannotRun):
                self.record(text, pending)
        self.assertEqual(json.dumps(self.labels), before)

    def test_recording_what_is_already_labelled_is_refused(self):
        _, pending = self.review([self.new])
        key = next(iter(pending))
        self.labels = self.record(f"{key}\tact\tSame job.", pending)
        with self.assertRaises(run.CannotRun):
            self.record(f"{key}\tact\tSame job.", pending)

    def test_the_label_file_is_rewritten_byte_for_byte(self):
        text = (Path(run.__file__).parent / "labels.json").read_text()
        self.assertEqual(run.dump_labels(json.loads(text)), text)


def merge(*members, **extra):
    return {"project": "koel", "commit": "abc", "members": [list(member) for member in members], **extra}


class Merges(unittest.TestCase):
    PLAIN = merge(("a.php", 1, 5), ("b.php", 1, 5))
    MISS = merge(("c.php", 1, 5), ("d.php", 1, 5), miss="different loop")

    def test_scoring(self):
        cases = [
            ("kept", self.PLAIN, True, True, 0, 0, 0),
            ("merge lost", self.PLAIN, True, False, 1, 0, 0),
            ("merge never found", self.PLAIN, False, False, 1, 0, 0),
            ("still missed", self.MISS, False, False, 0, 1, 0),
            ("miss now found", self.MISS, False, True, 0, 0, 1),
            ("miss found before, lost now", self.MISS, True, False, 1, 1, 0),
        ]
        for name, entry, old, new, failures, missed, learned in cases:
            with self.subTest(name):
                score = run.score_merges([entry], [old], [new])
                self.assertEqual((len(score["failures"]), len(score["missed"]), len(score["learned"])), (failures, missed, learned))

    def test_freezing_keeps_misses_and_drops_lost_merges(self):
        lost = merge(("e.php", 1, 5), ("f.php", 1, 5))
        self.assertEqual(run.frozen([self.MISS, self.PLAIN, lost], [False, True, False]), [self.MISS, self.PLAIN])

    def test_entries_that_could_never_be_found_stop_the_run(self):
        with tempfile.TemporaryDirectory() as temporary:
            folder = Path(temporary)
            (folder / "a.php").write_text("1\n2\n3\n")
            run.check_entry(merge(("a.php", 1, 3)), folder, pinned="abc")
            cases = {
                "no such file": merge(("z.php", 1, 3)),
                "past the end": merge(("a.php", 1, 9)),
                "backwards": merge(("a.php", 3, 1)),
                "unused miss away from the pin": merge(("a.php", 1, 3), commit="old", miss="dead code"),
            }
            for name, entry in cases.items():
                with self.subTest(name), self.assertRaises(run.CannotRun):
                    run.check_entry(entry, folder, pinned="abc")

    def test_an_entry_can_name_its_own_folder(self):
        project = {"folders": ["app", "resources"]}
        self.assertEqual(run.entry_folder(project, merge()), "app")
        self.assertEqual(run.entry_folder(project, merge(folder="resources/js")), "resources/js")


PROJECTS = """# comment
small	https://example.test/small.git	abc	app	php:app	quick
large	https://example.test/large.git	def	app,resources	vue:resources,ts:resources	full
"""


class Projects(unittest.TestCase):
    def test_tiers(self):
        projects = run.parse_projects(PROJECTS)
        self.assertEqual(list(run.select(projects, quick=True)), ["small"])
        self.assertEqual(list(run.select(projects, quick=False)), ["small", "large"])
        self.assertEqual(projects["large"]["planted"], [["vue", "resources"], ["ts", "resources"]])

    def test_a_snapshot_is_not_reused_when_the_folders_change(self):
        project = run.parse_projects(PROJECTS)["large"]
        narrower = {**project, "folders": ["app"]}
        self.assertNotEqual(run.snapshot_path(project, "abc"), run.snapshot_path(narrower, "abc"))

    def test_a_snapshot_keeps_what_the_project_leaves_out_of_its_releases(self):
        with tempfile.TemporaryDirectory() as temporary:
            origin = Path(temporary) / "origin"
            (origin / "resources" / "js").mkdir(parents=True)
            (origin / "resources" / "js" / "app.ts").write_text("const a = 1;\n")
            (origin / ".gitattributes").write_text("/resources/js export-ignore\n")
            git = ["git", "-C", str(origin), "-c", "user.name=bench", "-c", "user.email=bench@example.test"]
            for args in (["init", "-q"], ["add", "-A"], ["commit", "-qm", "one"]):
                subprocess.run([*git, *args], check=True, capture_output=True)
            commit = subprocess.run([*git, "rev-parse", "HEAD"], check=True, capture_output=True, text=True).stdout.strip()
            project = {"name": "p", "repo": str(origin), "folders": ["resources"]}
            with unittest.mock.patch.object(run, "CACHE", Path(temporary) / "cache"), unittest.mock.patch.object(run, "log"):
                self.assertTrue((run.snapshot(project, commit) / "resources" / "js" / "app.ts").is_file())

    def test_only_changed_comparisons_are_printed(self):
        lines = [
            "a/app exact: 4 code groups, 0 lost, 0 added, 0 now part of a component, same order; markup 1 -> 1",
            "a/app similar: 4 code groups, 1 lost, 0 added, 0 now part of a component, same order; markup 1 -> 1",
            "a/app related: 4 code groups, 0 lost, 0 added, 0 now part of a component, same order; markup 1 -> 2",
        ]
        self.assertEqual([row[1] for row in run.changed_rows(lines)], ["similar", "related"])


class Recall(unittest.TestCase):
    def test_typescript_pairs_are_counted(self):
        with tempfile.TemporaryDirectory() as temporary:
            edit = Path(temporary) / "planted" / "one_edit"
            edit.mkdir(parents=True)
            for name in ("o_0.ts", "m_0.ts", "o_1.ts", "m_1.ts"):
                (edit / name).touch()
            stub = Path(temporary) / "stub.sh"
            stub.write_text("#!/bin/sh\nprintf '# one\\n  o_0.ts:1\\n  m_0.ts:1\\n# two\\n  o_1.ts:1\\n'\n")
            os.chmod(stub, 0o755)
            out = subprocess.run([SPIKE / "recall.sh", edit.parent, stub], capture_output=True, text=True, check=True).stdout
            self.assertRegex(out, r"one_edit\s+1 /\s+2")


FUNCTION = """export function total(items: Item[], rate = 2): number {
    const open = 'a { brace';
    const re = /[{}]+/g;
    // a comment with a }
    const label = `sum ${items.length} {`;
    return items.reduce((sum, item) => sum + item.price * rate, 0);
}"""

SOURCES = {
    "function declaration": (FUNCTION, 1),
    "arrow in a const": ("const save = async (id: number) => {\n    await api.save(id);\n    reload(id);\n    close();\n};", 1),
    "signature over several lines": (
        "function make<T extends Base>(\n    first: T,\n    second: T,\n): T[] {\n    const all = [first, second];\n    sort(all);\n    return all;\n}",
        1,
    ),
    "class method": ("class Store {\n    load(id: string): void {\n        const row = this.find(id);\n        this.rows.push(row);\n        this.emit(row);\n    }\n}", 1),
    "too short": ("function id(a) {\n    return a;\n}", 0),
    "control flow is not a method": ("if (ready) {\n    one();\n    two();\n    three();\n}", 0),
    "overload without a body": ("function f(a: string): void;\nfunction f(a: number): void;", 0),
}


class PlantTypeScript(unittest.TestCase):
    def test_functions_are_cut_out_whole(self):
        for name, (source, expected) in SOURCES.items():
            with self.subTest(name):
                found = plant_ts.functions(source)
                self.assertEqual(len(found), expected)
                for block in found:
                    self.assertTrue(plant_ts.balanced(block), block)
                    self.assertTrue(block[-1].lstrip().startswith("}"))

    def test_typescript_is_read_from_vue_script_blocks(self):
        vue = f'<script setup lang="ts">\n{FUNCTION}\n</script>\n<template><div /></template>\n'
        self.assertEqual(len(plant_ts.functions(plant_ts.script_of(vue))), 1)
        self.assertEqual(plant_ts.script_of("<script>\nconst a = 1;\n</script>"), "")

    def test_each_edit_changes_the_copy_and_keeps_it_whole(self):
        block = plant_ts.functions(FUNCTION.replace("const open", "this.log.write(open);\n    const open"))[0]
        host = plant_ts.functions(SOURCES["arrow in a const"][0])[0]
        for name, edit in plant_ts.EDITS.items():
            with self.subTest(name):
                copy = edit(list(block), host)
                self.assertNotEqual(copy, block)
                self.assertTrue(plant_ts.balanced(copy), "\n".join(copy))

    def test_planting_twice_gives_the_same_files(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / "src"
            source.mkdir()
            (source / "a.ts").write_text(FUNCTION + "\n" + SOURCES["arrow in a const"][0] + "\n")
            trees = []
            for out in ("first", "second"):
                subprocess.run([sys.executable, "-I", SPIKE / "plant_ts.py", source, Path(temporary) / out], check=True, capture_output=True)
                root = Path(temporary) / out
                trees.append({str(path.relative_to(root)): path.read_text() for path in sorted(root.rglob("*.ts"))})
            self.assertEqual(trees[0], trees[1])
            self.assertIn("drift_heavy/m_0.ts", trees[0])


VUE = """<script setup lang="ts">
const size = 'btn-sm';
</script>
<template>
    <div>
        <button class="btn-sm" @click="save">Save</button>
    </div>
</template>
"""


class History(unittest.TestCase):
    def test_only_template_edits_count(self):
        diff = """diff --git a/x.vue b/x.vue
--- a/x.vue
+++ b/x.vue
@@ -2 +2 @@
-const size = 'btn-sm';
+const size = 'btn-lg';
@@ -6 +6 @@
-        <button class="btn-sm" @click="save">Save</button>
+        <button class="btn-lg" @click="save">Save</button>
"""
        edits = history.template_edits(diff, {"x.vue": VUE})
        removed = ('<button class="btn-sm" @click="save">Save</button>',)
        added = ('<button class="btn-lg" @click="save">Save</button>',)
        self.assertEqual(edits, {(removed, added): {"x.vue"}})
        self.assertTrue(history.contains(VUE, removed))
        self.assertFalse(history.contains(VUE, added))

    def test_closing_tags_alone_are_not_an_edit(self):
        diff = "--- a/x.vue\n+++ b/x.vue\n@@ -7 +7 @@\n-    </div>\n+    </section>\n"
        self.assertEqual(history.template_edits(diff, {"x.vue": VUE}), {})

    def test_template_matches_can_be_left_out(self):
        output = (
            "a.vue:1-9 save\n  unchanged exact 1.00 b.vue:1-9 save\n    still has 3: x\n"
            "a.vue:20-30 <div>\n  unchanged similar 0.70 c.vue:2-9 <div>\n"
        )
        self.assertEqual(history.named(output, scripts_only=False), {"b.vue", "c.vue"})
        self.assertEqual(history.named(output, scripts_only=True), {"b.vue"})
        self.assertEqual(history.named("no unchanged copies to look at\n", scripts_only=False), set())

    def test_an_estimate_counts_the_groups_in_removed_code_once(self):
        ranges = [("a.vue", 1, 40), ("b.vue", 1, 40)]
        whole = group(("a.vue", "<div>", 1, 30), ("b.vue", "<div>", 1, 30), removable=25, kind="elements")
        part = group(("a.vue", "<a>", 2, 5), ("b.vue", "<a>", 2, 5), removable=9, kind="elements")
        other = group(("a.vue", "<b>", 31, 8), ("b.vue", "<b>", 31, 8), removable=6, kind="elements")
        mostly_elsewhere = group(("a.vue", "<p>", 1, 9), ("y.vue", "<p>", 1, 9), ("z.vue", "<p>", 1, 9), removable=50)
        one_copy = group(("b.vue", "<i>", 1, 9), ("z.vue", "<i>", 1, 9), removable=50)
        self.assertEqual(history.estimate([part, whole, other, mostly_elsewhere, one_copy], ranges), 31)


if __name__ == "__main__":
    unittest.main()

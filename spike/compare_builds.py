"""Shows what a change to matching did to real codebases: code groups lost, added or put in another order.
Usage: compare_builds.py <old binary> <new binary> <dir>..."""

import json
import subprocess
import sys

old, new, *folders = sys.argv[1:]
CODE = ("functions", "statements")


def groups(binary, folder, level):
    command = [binary, "scan", folder, "--json", "--all", "--level", level]
    found = json.loads(subprocess.run(command, capture_output=True, text=True, check=True).stdout)["groups"]
    # An id that one build prints and the other does not is not a change to matching.
    return [{key: value for key, value in group.items() if key != "id"} for group in found]


def places(group):
    return {(member["path"], member["start"], member["end"]) for member in group["members"]}


for folder in folders:
    for level in ("exact", "similar", "related"):
        before, after = groups(old, folder, level), groups(new, folder, level)
        components = [places(group) for group in after if group["kind"] == "components"]
        code = [[group for group in side if group["kind"] in CODE] for side in (before, after)]
        gone = [group for group in code[0] if group not in code[1]]
        folded = [group for group in gone if any(places(group) <= whole for whole in components)]
        added = [group for group in code[1] if group not in code[0]]
        kept = [[group for group in side if group in code[1 - at]] for at, side in enumerate(code)]
        order = "same order" if kept[0] == kept[1] else "ORDER CHANGED"
        print(
            f"{folder} {level}: {len(code[0])} code groups, {len(gone) - len(folded)} lost, "
            f"{len(added)} added, {len(folded)} now part of a component, {order}; "
            f"markup {len(before) - len(code[0])} -> {len(after) - len(code[1])}"
        )

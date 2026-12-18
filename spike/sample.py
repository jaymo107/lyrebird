"""Hand-reads `unused` results once. Verdicts are kept, so a later build is scored without reading.

  sample.py show <binary> [set...]      review packets for sampled items nobody has judged
  sample.py judge [--wrong 2,7]         records the last `show`: those numbers wrong, the rest right
  sample.py score <binary> [set...]     how many listed items are known right, wrong or unread

Right: nothing in the application calls it, including a dependency calling it back.
Wrong: something does, or you cannot tell. N=15 and SEED=2026 change the sample, and CLASSES=1
samples only classes, traits, interfaces and enums."""

import json
import os
import random
import re
import subprocess
import sys

sys.dont_write_bytecode = True

from corpus import CLONES, projects, unused

PENDING = os.path.join(CLONES, "pending.json")
FIELDS = ["project", "commit", "path", "name", "verdict"]


def verdicts(path):
    if not os.path.exists(path):
        return {}
    with open(path) as file:
        rows = [line.rstrip("\n").split("\t") for line in file][1:]
    return {tuple(row[:4]): row[4] for row in rows}


def key(project, item):
    return (project["name"], project["commit"][:12], item["path"], item["name"])


def listed(binary, project):
    report, why_not = unused(binary, project)
    if report is None:
        sys.exit(f"{project['name']}: {why_not}")
    return report["items"]


def search(folder, *args):
    done = subprocess.run(["grep", "-rnE", *args], capture_output=True, text=True, errors="replace", cwd=folder)
    return done.stdout.splitlines()


def packet(folder, item):
    """What it takes to judge one item: its class, its signature and what might call it unnamed."""
    with open(os.path.join(folder, item["path"]), errors="replace") as file:
        source = file.read().split("\n")
    # A method is `Class::method` and a class is `trait Name`, so their verdicts never collide.
    name = re.split("::| ", item["name"])[-1]
    header = [l.strip() for l in source if re.match(r"\s*((abstract|final|readonly) )*(class|trait|enum) ", l)][:1]
    uses = [l.strip().rstrip(";") for l in source if re.match(r"    use [A-Z\\]\w*", l)][:4]
    body = [l.strip() for l in source[item["start"] : item["end"]] if l.strip() not in ("{", "}", "")][:2]
    above = [l.strip() for l in source[max(0, item["start"] - 8) : item["start"] - 1]]
    note = [l.strip(" *\t/") for l in above if l.startswith(("/", "*"))]
    lines = [
        f"{item['path']}:{item['start']} {item['name']}",
        "    " + " ".join(header + uses)[:140],
        f"    {source[item['start'] - 1].strip()[:110]} | {' / '.join(body)[:100]}",
    ]
    doc = " ".join(l for l in note if l)[-90:]
    if doc:
        lines.append(f"    doc: {doc}")
    if os.path.isdir(os.path.join(folder, "vendor")):
        hits = search(folder, "--include=*.php", rf"\b{name}\b", "vendor")
        if hits:
            declared = [h for h in hits if re.search(rf"function\s+&?{name}\b", h)]
            files = " ; ".join(h.split(":")[0].split("/src/")[-1] for h in (declared or hits)[:3])
            lines.append(f"    vendor: {len(hits)} mentions, {len(declared)} declare it: {files[:120]}")
    parts = re.match(r"_*([a-z0-9]+)([A-Z]\w+)$", name) or re.match(r"([a-z0-9]+)_(\w+)$", name)
    if parts:
        start, rest = parts.groups()
        built = search(
            folder,
            "--include=*.php",
            "--include=*.js",
            "--include=*.twig",
            "--exclude-dir=vendor",
            "--exclude-dir=node_modules",
            "--exclude-dir=public",
            "--exclude-dir=dist",
            rf"""['"]{start}['"]\s*\.|['"]{start}\{{?\$|\.\s*['"]{rest}['"]""",
            ".",
        )
        if built:
            lines.append(f"    built? {len(built)}: " + " ; ".join(b[:90] for b in built[:2]))
    if " " in item["name"]:
        own = os.path.basename(os.path.dirname(item["path"]))
        by_folder = search(
            folder,
            "--include=*.php",
            "--include=*.json",
            "--include=*.xml",
            "--include=*.y*ml",
            "--exclude-dir=vendor",
            "--exclude-dir=node_modules",
            rf"""[\\/'"]{own}(\\\\|/|['"])""",
            ".",
        )
        by_folder = [h for h in by_folder if not re.search(r":\d+:\s*(use|namespace) ", h)]
        if by_folder:
            lines.append(f"    folder? {len(by_folder)}: " + " ; ".join(h[:110] for h in by_folder[:3]))
    return "\n".join(lines)


def show(binary, sets):
    count, seed = int(os.environ.get("N", 15)), int(os.environ.get("SEED", 2026))
    pending = []
    for project in projects(sets):
        items = listed(binary, project)
        if os.environ.get("CLASSES"):
            items = [item for item in items if " " in item["name"]]
        random.seed(seed)
        known = verdicts(project["verdicts"])
        for item in random.sample(items, min(count, len(items))):
            if key(project, item) in known:
                continue
            pending.append({"file": project["verdicts"], "key": key(project, item)})
            print(f"#{len(pending)} {project['name']} {packet(project['dir'], item)}")
    os.makedirs(CLONES, exist_ok=True)
    with open(PENDING, "w") as file:
        json.dump(pending, file)
    print(f"{len(pending)} to judge")


def record(rows):
    """`rows` are (verdicts file, key, verdict)."""
    for path in sorted({row[0] for row in rows}):
        known = verdicts(path)
        known.update({tuple(key): verdict for file, key, verdict in rows if file == path})
        with open(path, "w") as file:
            file.write("\t".join(FIELDS) + "\n")
            file.writelines("\t".join([*key, verdict]) + "\n" for key, verdict in sorted(known.items()))


def judge(args):
    if args and (len(args) != 2 or args[0] != "--wrong"):
        sys.exit(__doc__)
    if not os.path.exists(PENDING):
        sys.exit("nothing shown yet")
    wrong = {int(number) for number in args[1].split(",")} if args else set()
    with open(PENDING) as file:
        pending = json.load(file)
    if wrong - set(range(1, len(pending) + 1)):
        sys.exit(f"the last show had {len(pending)} items")
    record(
        [
            (item["file"], item["key"], "wrong" if number in wrong else "right")
            for number, item in enumerate(pending, 1)
        ]
    )
    os.remove(PENDING)
    print(f"recorded {len(pending) - len(wrong)} right, {len(wrong)} wrong")


def score(binary, sets):
    totals = [0, 0, 0, 0]
    wrong_ones = []
    for project in projects(sets):
        at = (project["name"], project["commit"][:12])
        known = {k: v for k, v in verdicts(project["verdicts"]).items() if k[:2] == at}
        now = {key(project, item) for item in listed(binary, project)}
        right = sum(known.get(k) == "right" for k in now)
        wrong = sorted(k for k in now if known.get(k) == "wrong")
        dropped = sum(v == "right" and k not in now for k, v in known.items())
        row = [right, len(wrong), len(now) - right - len(wrong), dropped]
        totals = [a + b for a, b in zip(totals, row)]
        wrong_ones += [f"  wrong: {project['name']} {k[2]} {k[3]}" for k in wrong]
        print(f"{project['name']:<18} {row[0]} right, {row[1]} wrong, {row[2]} unread, {row[3]} right no longer listed")
    judged = totals[0] + totals[1]
    precision = f"{100 * totals[0] // judged}%" if judged else "-"
    print(f"total: {totals[0]}/{judged} right ({precision}), {totals[2]} unread, {totals[3]} right no longer listed")
    print("\n".join(wrong_ones[:20]))


if __name__ == "__main__":
    command, *rest = sys.argv[1:] or ["help"]
    if command == "show" and rest:
        show(os.path.abspath(rest[0]), rest[1:])
    elif command == "judge":
        judge(rest)
    elif command == "score" and rest:
        score(os.path.abspath(rest[0]), rest[1:])
    else:
        sys.exit(__doc__)

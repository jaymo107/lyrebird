#!/usr/bin/env python3
"""Did a change to Lyrebird help or hurt? Runs the old and the new binary over pinned public projects and prints one table.
Usage: bench/run.py <old binary> <new binary>
       bench/run.py --freeze <binary>     keep only the frozen merges this binary finds (run on main when the list changes)
It also scores the top 10 of `scan` and its (unused) marks against the hand labels in labels.json (see LABELS.md). Those never fail a run.
Exits 0 when nothing got worse, 1 when planted-copy recall dropped or a frozen merge went missing, 2 when it could not run.
Cache: $BENCH_CACHE, default ~/.cache/lyrebird-bench. About 3 GB (mostly Nextcloud), several minutes to fill the first time.
Local only, not for CI. Safe to start several runs at once: each cache entry is built under a lock and renamed into place.
Needs git, php, composer, python3."""

import fcntl
import hashlib
import json
import os
import re
import contextlib
import shutil
import subprocess
import sys
import time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
SPIKE = HERE.parent / "spike"
CACHE = Path(os.environ.get("BENCH_CACHE", Path.home() / ".cache" / "lyrebird-bench"))
PARSER_VERSION = "5.6.2"
LEVELS = ("exact", "similar", "related")
TOP = 10


class CannotRun(Exception):
    pass


def run(command, **kwargs):
    try:
        done = subprocess.run(command, capture_output=True, text=True, **kwargs)
    except FileNotFoundError as error:
        raise CannotRun(f"{command[0]} is not installed") from error
    if done.returncode != 0:
        raise CannotRun(f"{' '.join(map(str, command))} failed:\n{done.stderr.strip()[-600:]}")
    return done.stdout


def log(text):
    print(text, file=sys.stderr, flush=True)


def load_projects():
    projects = {}
    for line in (HERE / "projects.tsv").read_text().splitlines():
        if line.startswith("#") or not line.strip():
            continue
        name, repo, commit, folders, planted = line.split("\t")
        projects[name] = {
            "name": name,
            "repo": repo,
            "commit": commit,
            "folders": folders.split(","),
            "planted": [] if planted == "-" else [part.split(":") for part in planted.split(",")],
        }
    return projects


@contextlib.contextmanager
def locked(name):
    CACHE.mkdir(parents=True, exist_ok=True)
    with open(CACHE / f"{name}.lock", "w") as handle:
        fcntl.flock(handle, fcntl.LOCK_EX)
        yield


def snapshot(project, commit):
    """The project's scanned folders as of one commit, fetched without history or unrelated files."""
    target = CACHE / project["name"] / commit[:12]
    if (target / ".done").exists():
        return target
    with locked(project["name"]):
        if not (target / ".done").exists():
            build_snapshot(project, commit, target)
    return target


def build_snapshot(project, commit, target):
    repo = CACHE / project["name"] / "repo.git"
    if not repo.exists():
        run(["git", "init", "-q", "--bare", repo])
        run(["git", "-C", repo, "remote", "add", "origin", project["repo"]])
    log(f"fetching {project['name']} {commit[:12]}")
    run(["git", "-C", repo, "fetch", "-q", "--depth", "1", "--filter=blob:none", "origin", commit])
    temporary = Path(f"{target}.tmp")
    shutil.rmtree(temporary, ignore_errors=True)
    shutil.rmtree(target, ignore_errors=True)
    temporary.mkdir(parents=True)
    archive = subprocess.Popen(["git", "-C", repo, "archive", commit, *project["folders"]], stdout=subprocess.PIPE)
    run(["tar", "-x", "-C", temporary], stdin=archive.stdout)
    if archive.wait() != 0:
        raise CannotRun(f"git archive {project['name']} {commit} failed")
    (temporary / ".done").touch()
    temporary.rename(target)


def checkout(project):
    """The whole repository as a Git checkout: the unused pass needs one, and reads files outside the scanned folders."""
    target = CACHE / project["name"] / f"tree-{project['commit'][:12]}"
    if target.exists():
        return target
    with locked(project["name"]):
        if not target.exists():
            log(f"checking out {project['name']} {project['commit'][:12]}")
            temporary = Path(f"{target}.tmp")
            shutil.rmtree(temporary, ignore_errors=True)
            run(["git", "init", "-q", temporary])
            run(["git", "-C", temporary, "fetch", "-q", "--depth", "1", project["repo"], project["commit"]])
            run(["git", "-C", temporary, "checkout", "-q", "FETCH_HEAD"])
            temporary.rename(target)
    return target


def autoloader():
    directory = CACHE / "php-parser"
    autoload = directory / "vendor" / "autoload.php"
    if autoload.exists():
        return autoload
    with locked("php-parser"):
        if not autoload.exists():
            log(f"installing nikic/php-parser {PARSER_VERSION}")
            temporary = Path(f"{directory}.tmp")
            shutil.rmtree(temporary, ignore_errors=True)
            temporary.mkdir(parents=True)
            run(["composer", "require", f"nikic/php-parser:{PARSER_VERSION}", f"--working-dir={temporary}", "--no-interaction"])
            temporary.rename(directory)
    return autoload


def planted(project, kind, folder, source):
    """Planted copies, made once per project, edit script and parser version, so every run scores the same files."""
    script = SPIKE / ("plant.php" if kind == "php" else "plant_vue.py")
    key = hashlib.sha256(f"{script.read_bytes().decode()}{PARSER_VERSION}{project['commit']}{folder}".encode()).hexdigest()[:10]
    target = CACHE / project["name"] / f"planted-{kind}-{key}"
    if target.exists():
        return target
    with locked(project["name"]):
        if not target.exists():
            log(f"planting {kind} copies in {project['name']}")
            temporary = Path(f"{target}.tmp")
            shutil.rmtree(temporary, ignore_errors=True)
            command = (
                ["php", script, autoloader(), source / folder, temporary]
                if kind == "php"
                else ["python3", "-I", script, source / folder, temporary]
            )
            run(command)
            temporary.rename(target)
    return target


def recall(binary, directory):
    out = run([SPIKE / "recall.sh", directory, binary, "scan", "--all"])
    return {name: (int(found), int(total)) for name, found, total in re.findall(r"^(\S+)\s+(\d+) / +(\d+)", out, re.M)}


def scan(binary, folder):
    return json.loads(run([binary, "scan", folder, "--json", "--all"]))["groups"]


def overlaps(member, wanted):
    return member["path"] == wanted[0] and member["start"] <= wanted[2] and wanted[1] <= member["end"]


def merge_found(groups, merge):
    return any(
        sum(any(overlaps(member, wanted) for member in group["members"]) for wanted in merge["members"]) >= 2
        for group in groups
    )


def check_merges(project, merges, binaries):
    """For each frozen merge: is the group that was later merged still found, in the code as it stood just before?"""
    found = [[] for _ in binaries]
    for commit in sorted({merge["commit"] for merge in merges}):
        folder = snapshot(project, commit) / project["folders"][0]
        scans = [scan(binary, folder) for binary in binaries]
        for merge in (merge for merge in merges if merge["commit"] == commit):
            for at, groups in enumerate(scans):
                found[at].append(merge_found(groups, merge))
    return found


def compare(project, old, new):
    source = snapshot(project, project["commit"])
    folders = [source / folder for folder in project["folders"]]
    out = run(["python3", "-I", SPIKE / "compare_builds.py", old, new, *folders])
    return out.replace(f"{source}/", f"{project['name']}/")


def listed(groups):
    """The groups default `scan` lists, in its order."""
    return [group for group in groups if group["tier"] == "related" or group["removable"] > 0]


def member_key(member):
    return member["path"], member["name"], member["end"] - member["start"] + 1


def find_label(group, labels):
    """The label sharing at least two members and half of the smaller side, by file, name and size. Never by rank."""
    mine = Counter(map(member_key, group["members"]))
    best, best_score = None, 0
    for label in labels:
        wanted = Counter(map(tuple, label[3]))
        shared = sum((mine & wanted).values())
        if shared >= 2 and shared * 2 >= min(sum(mine.values()), sum(wanted.values())):
            score = shared / sum((mine | wanted).values())
            if score > best_score:
                best, best_score = label, score
    return best


def marked(groups):
    """Which groups and which members `scan` marks (unused)."""
    some = [group for group in groups if any(member.get("unused") for member in group["members"])]
    return len(some), {(member["path"], member["name"]) for group in some for member in group["members"] if member.get("unused")}


def project_job(project, merges, binaries):
    source = snapshot(project, project["commit"])
    result = {"recall": {}, "merges": None, "compare": None, "scans": None}
    if len(binaries) == 2:
        result["compare"] = compare(project, *binaries)
        tree = checkout(project)
        result["scans"] = [json.loads(run([binary, "scan", tree, "--json"]))["groups"] for binary in binaries]
    for kind, folder in project["planted"]:
        directory = planted(project, kind, folder, source)
        result["recall"][kind] = [recall(binary, directory) for binary in binaries]
    if merges:
        result["merges"] = check_merges(project, merges, binaries)
    return result


def run_all(projects, merges, binaries):
    autoloader()
    by_project = {name: [merge for merge in merges if merge["project"] == name] for name in projects}
    with ThreadPoolExecutor(max_workers=min(4, os.cpu_count() or 1)) as pool:
        futures = {name: pool.submit(project_job, project, by_project[name], binaries) for name, project in projects.items()}
        return {name: future.result() for name, future in futures.items()}


def write_merges(merges):
    lines = [json.dumps(merge, separators=(",", ":")) for merge in merges]
    (HERE / "merges.json").write_text("[\n" + ",\n".join(lines) + "\n]\n")


def freeze(binary):
    projects = load_projects()
    merges = json.loads((HERE / "merges.json").read_text())
    results = run_all(projects, merges, [binary])
    kept = []
    for name in projects:
        mine = [merge for merge in merges if merge["project"] == name]
        if mine:
            kept += [merge for merge, ok in zip(sorted_by_commit(mine), results[name]["merges"][0]) if ok]
    write_merges(kept)
    print(f"froze {len(kept)} of {len(merges)} merges")


def sorted_by_commit(merges):
    return sorted(merges, key=lambda merge: merge["commit"])


def table(rows):
    widths = [max(len(str(row[i])) for row in rows) for i in range(len(rows[0]))]
    return "\n".join("  ".join(str(cell).ljust(width) for cell, width in zip(row, widths)).rstrip() for row in rows)


def report(projects, merges, results):
    failures = []
    print("Groups, old -> new (lost and added groups are for reading; they do not fail the run)")
    rows = [("folder", "level", "groups", "lost", "added", "in component", "order", "markup")]
    pattern = re.compile(r"^(\S+) (\w+): (\d+) code groups, (\d+) lost, (\d+) added, (\d+) now part of a component, (.+?); markup (\d+ -> \d+)$")
    for name in projects:
        for line in results[name]["compare"].splitlines():
            rows.append(pattern.match(line).groups())
    print(table(rows))

    print("\nPlanted copies found, old -> new")
    totals = {}
    for name in projects:
        for kind, (old, new) in results[name]["recall"].items():
            for edit in old:
                before, after = old[edit], new[edit]
                total = totals.setdefault(f"{kind}/{edit}", [0, 0, 0])
                total[0] += before[0]
                total[1] += after[0]
                total[2] += before[1]
                if after[0] < before[0]:
                    failures.append(f"{name} {kind}/{edit}: found {before[0]} -> {after[0]} of {before[1]}")
    rows = [("edit", "old", "new", "of", "change")]
    for edit, (before, after, total) in sorted(totals.items()):
        rows.append((edit, before, after, total, f"{after - before:+d}"))
    print(table(rows))

    print("\nFrozen real merges still found")
    rows = [("project", "frozen", "old", "new")]
    for name in projects:
        mine = sorted_by_commit([merge for merge in merges if merge["project"] == name])
        if not mine:
            continue
        old, new = results[name]["merges"]
        rows.append((name, len(mine), sum(old), sum(new)))
        for merge, ok in zip(mine, new):
            if not ok:
                first = merge["members"][0]
                failures.append(f"{name} merge at {merge['commit'][:10]} missing: {first[0]}:{first[1]}-{first[2]} and {len(merge['members']) - 1} more")
    print(table(rows))

    report_labels(projects, results, json.loads((HERE / "labels.json").read_text()))

    print("\n" + ("FAIL" if failures else "PASS"))
    for failure in failures:
        print(f"  {failure}")
    return 1 if failures else 0


def describe(group):
    first = group["members"][0]
    more = f" and {len(group['members']) - 1} more" if len(group["members"]) > 1 else ""
    return f"{group['kind']} {first['path']}:{first['start']}-{first['end']} {first['name']}".rstrip() + more


def report_labels(projects, results, labels):
    print(f"\nTop {TOP} of `scan` on the whole checkout against hand labels (AI judgements, see bench/LABELS.md), old -> new")
    rows = [("project", "act", "not", "unread", "precision")]
    totals = [Counter(), Counter()]
    notes = {"To read: in the new top 10, not labelled": [], "Labelled not, entered the top 10": [], "Labelled act, left the top 10": []}
    for name in projects:
        mine = [label for label in labels["top"] if label[0] == name]
        tops = []
        for groups, total in zip(results[name]["scans"], totals):
            top = [(group, find_label(group, mine)) for group in listed(groups)[:TOP]]
            tops.append(top)
            total.update(label[1] if label else "unread" for _, label in top)
        old, new = [Counter(label[1] if label else "unread" for _, label in top) for top in tops]
        rows.append(score_row(name, old, new))
        before = [label for _, label in tops[0]]
        for rank, (group, label) in enumerate(tops[1], 1):
            if not label:
                notes["To read: in the new top 10, not labelled"].append(f"{name} #{rank} {describe(group)}")
            elif label[1] == "not" and label not in before:
                notes["Labelled not, entered the top 10"].append(f"{name} #{rank} {describe(group)}: {label[4]}")
        after = [label for _, label in tops[1]]
        everywhere = [find_label(group, mine) for group in listed(results[name]["scans"][1])]
        for group, label in tops[0]:
            if label and label[1] == "act" and label not in after:
                now = f"now #{everywhere.index(label) + 1}" if label in everywhere else "gone"
                notes["Labelled act, left the top 10"].append(f"{name} {describe(group)}: {now}")
    rows.append(score_row("all", *totals))
    print(table(rows))
    for title, lines in notes.items():
        if lines:
            print(f"{title}:")
            print("\n".join(f"  {line}" for line in lines))
    report_marks(projects, results, labels["unused"])


def precision(count):
    """Share of the top worth acting on. An unread group may be either, so it widens the figure to a range."""
    act, unread = count.get("act", 0), count.get("unread", 0)
    size = act + count.get("not", 0) + unread
    if not size:
        return "-"
    low, high = round(100 * act / size), round(100 * (act + unread) / size)
    if low == high:
        return f"{low}%"
    return f"{low}-{high}%"


def score_row(name, old, new):
    cells = [f"{old[key]} -> {new[key]}" for key in ("act", "not", "unread")]
    return (name, *cells, f"{precision(old)} -> {precision(new)}")


def report_marks(projects, results, labels):
    print("\nMarked (unused) in `scan`, old -> new (right: nothing in the repository refers to it)")
    rows = [("project", "groups", "members", "right", "wrong", "unread")]
    verdicts = {(project, path, name): verdict for project, path, name, verdict, _ in labels}
    unread = []
    for project in projects:
        (old_groups, old), (new_groups, new) = [marked(groups) for groups in results[project]["scans"]]
        if not old and not new:
            continue
        old_count, new_count = [Counter(verdicts.get((project, *member), "unread") for member in side) for side in (old, new)]
        cells = [f"{old_count[key]} -> {new_count[key]}" for key in ("right", "wrong", "unread")]
        rows.append((project, f"{old_groups} -> {new_groups}", f"{len(old)} -> {len(new)}", *cells))
        for member in sorted(new):
            verdict = verdicts.get((project, *member))
            if not verdict:
                unread.append(f"{project} {member[0]} {member[1]}")
            elif verdict == "wrong" and member not in old:
                unread.append(f"{project} {member[0]} {member[1]} (labelled wrong, newly marked)")
    if len(rows) == 1:
        rows.append(("none",) + ("-",) * 5)
    print(table(rows))
    for line in unread:
        print(f"  {line}")


def main(argv):
    started = time.time()
    projects = load_projects()
    if argv[:1] == ["--freeze"] and len(argv) == 2:
        freeze(argv[1])
        return 0
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    binaries = [str(Path(binary).resolve()) for binary in argv]
    merges = sorted_by_commit(json.loads((HERE / "merges.json").read_text()))
    results = run_all(projects, merges, binaries)
    code = report(projects, merges, results)
    log(f"{time.time() - started:.0f}s")
    return code


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except CannotRun as error:
        print(f"bench: {error}", file=sys.stderr)
        sys.exit(2)

#!/usr/bin/env python3
"""Did a change to Lyrebird help or hurt? Runs the old and the new binary over pinned public projects and prints one table.
Usage: bench/run.py <old binary> <new binary>
       bench/run.py --freeze <binary>     keep only the frozen merges this binary finds (run on main when the list changes)
Exits 0 when nothing got worse, 1 when planted-copy recall dropped or a frozen merge went missing, 2 when it could not run.
Cache: $BENCH_CACHE, default ~/.cache/lyrebird-bench. About 2 GB (mostly Nextcloud), several minutes to fill the first time.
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
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
SPIKE = HERE.parent / "spike"
CACHE = Path(os.environ.get("BENCH_CACHE", Path.home() / ".cache" / "lyrebird-bench"))
PARSER_VERSION = "5.6.2"
LEVELS = ("exact", "similar", "related")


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


def project_job(project, merges, binaries):
    source = snapshot(project, project["commit"])
    result = {"recall": {}, "merges": None, "compare": None}
    if len(binaries) == 2:
        result["compare"] = compare(project, *binaries)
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

    print("\n" + ("FAIL" if failures else "PASS"))
    for failure in failures:
        print(f"  {failure}")
    return 1 if failures else 0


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

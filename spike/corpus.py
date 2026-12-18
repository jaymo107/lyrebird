"""Runs lyrebird over a fixed set of real projects and prints only what needs reading.

  corpus.py setup [set...]                  fetch each project at its pinned commit
  corpus.py run <binary> [set...]           one line per project for scan and unused
  corpus.py compare <old> <new> [set...]    what the new build lost, added or prices differently

A set is tune, check or clean1 to clean5; none means all of them. Public projects are in corpus.json.
Your own go in a file of the same shape, with "path" (an existing copy) instead of "url" and
"commit", named by LYREBIRD_PRIVATE_CORPUS. Keep it out of Git.
Clones go to LYREBIRD_CORPUS_DIR (default ~/.cache/lyrebird-corpus)."""

import json
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
CLONES = os.path.expanduser(os.environ.get("LYREBIRD_CORPUS_DIR", "~/.cache/lyrebird-corpus"))
TIMEOUT = 300
SHOWN = 5


def projects(sets=()):
    """Each project with its folder and the file its verdicts are kept in."""
    files = [(os.path.join(HERE, "corpus.json"), os.path.join(HERE, "verdicts.tsv"))]
    private = os.environ.get("LYREBIRD_PRIVATE_CORPUS")
    if private:
        files.append((private, os.path.splitext(private)[0] + ".verdicts.tsv"))
    found = []
    for corpus, verdicts in files:
        with open(corpus) as file:
            for project in json.load(file):
                if sets and project["set"] not in sets:
                    continue
                project["dir"] = os.path.expanduser(project.get("path") or os.path.join(CLONES, project["name"]))
                project["verdicts"] = verdicts
                if "commit" not in project:
                    project["commit"] = git(project["dir"], "rev-parse", "HEAD")
                found.append(project)
    return found


def git(folder, *args):
    return subprocess.run(["git", "-C", folder, *args], capture_output=True, text=True, check=True).stdout.strip()


def public(sets):
    with open(os.path.join(HERE, "corpus.json")) as file:
        return [project for project in json.load(file) if not sets or project["set"] in sets]


def setup(sets):
    for project in public(sets):
        folder = os.path.join(CLONES, project["name"])
        if not os.path.isdir(folder):
            os.makedirs(folder)
            git(folder, "init", "-q")
            git(folder, "remote", "add", "origin", project["url"])
            git(folder, "fetch", "-q", "--depth", "1", "origin", project["commit"])
            git(folder, "checkout", "-q", "FETCH_HEAD")
        at = git(folder, "rev-parse", "HEAD")
        note = "" if at == project["commit"] else f"  WRONG COMMIT, expected {project['commit'][:12]}"
        print(f"{project['name']} {at[:12]}{note}")


def lyrebird(binary, *args):
    """The parsed --json report and the seconds it took, or None and the reason."""
    started = time.time()
    try:
        done = subprocess.run([binary, *args, "--json"], capture_output=True, text=True, timeout=TIMEOUT)
    except subprocess.TimeoutExpired:
        return None, f"over {TIMEOUT}s"
    if done.returncode != 0:
        return None, "no such command" if "unrecognized subcommand" in done.stderr else done.stderr.strip()[:80]
    return json.loads(done.stdout), time.time() - started


def scan(binary, project):
    return lyrebird(binary, "scan", os.path.join(project["dir"], project.get("scan", "app")), "--all")


def unused(binary, project):
    return lyrebird(binary, "unused", project["dir"])


def removable(report):
    return sum(group["removable"] for group in report["groups"])


def saving(report):
    return sum(group["removable"] > 0 for group in report["groups"])


def lines_of(items):
    return sum(item["end"] - item["start"] + 1 for item in items)


def run(binary, sets):
    for project in projects(sets):
        report, took = scan(binary, project)
        found = f"{len(report['groups'])} groups, {saving(report)} save ~{removable(report)} lines, {took:.1f}s" if report else took
        listed, seconds = unused(binary, project)
        nothing = f"{len(listed['items'])} items ~{lines_of(listed['items'])} lines, {seconds:.1f}s" if listed else seconds
        print(f"{project['name']:<18} scan {found} | unused {nothing}")


def covered_lines(group):
    return {(member["path"], line) for member in group["members"] for line in range(member["start"], member["end"] + 1)}


def place(group):
    return (group["kind"], tuple((m["path"], m["start"], m["end"]) for m in group["members"]))


def uncovered(groups, others):
    """Groups that no single group on the other side holds more than half of."""
    same = {place(other) for other in others}
    lines = [covered_lines(other) for other in others]
    found = []
    for group in groups:
        if place(group) in same:
            continue
        own = covered_lines(group)
        if not any(len(own & other) * 2 > len(own) for other in lines):
            found.append(group)
    return found


def described(group):
    first = group["members"][0]
    return f"{group['kind']} x{len(group['members'])} ~{group['removable']} {first['path']}:{first['start']}-{first['end']} {first['name']}"


def shown(label, lines):
    for line in lines[:SHOWN]:
        print(f"  {label} {line}")
    if len(lines) > SHOWN:
        print(f"  {label} +{len(lines) - SHOWN} more")


def compare_scan(old, new):
    before = {place(group): group for group in old["groups"]}
    repriced = [
        (before[place(group)]["removable"], group)
        for group in new["groups"]
        if place(group) in before and before[place(group)]["removable"] != group["removable"]
    ]
    lost = uncovered(old["groups"], new["groups"])
    added = uncovered(new["groups"], old["groups"])
    print(
        f"  scan groups {len(old['groups'])}->{len(new['groups'])}, save {removable(old)}->{removable(new)}, "
        f"{len(lost)} lost, {len(added)} new, {len(repriced)} re-priced"
    )
    largest = lambda group: -group["removable"]
    shown("lost", [described(group) for group in sorted(lost, key=largest)])
    shown("new", [described(group) for group in sorted(added, key=largest)])
    changed = sorted(repriced, key=lambda pair: -abs(pair[1]["removable"] - pair[0]))
    shown("price", [f"{was} -> {described(group)}" for was, group in changed])


def compare_unused(old, new):
    before, after = ({(i["path"], i["name"]) for i in report["items"]} for report in (old, new))
    print(f"  unused items {len(before)}->{len(after)}")
    shown("lost", [f"{path} {name}" for path, name in sorted(before - after)])
    shown("new", [f"{path} {name}" for path, name in sorted(after - before)])


def compare(old, new, sets):
    for project in projects(sets):
        print(project["name"], flush=True)
        for command, differences in ((scan, compare_scan), (unused, compare_unused)):
            (before, why_not), (after, or_why) = command(old, project), command(new, project)
            if before and after:
                differences(before, after)
            elif not (why_not == or_why == "no such command"):
                print(f"  {command.__name__}: old {'ran' if before else why_not}, new {'ran' if after else or_why}")


if __name__ == "__main__":
    command, *rest = sys.argv[1:] or ["help"]
    if command == "setup":
        setup(rest)
    elif command == "run" and rest:
        run(os.path.abspath(rest[0]), rest[1:])
    elif command == "compare" and len(rest) >= 2:
        compare(os.path.abspath(rest[0]), os.path.abspath(rest[1]), rest[2:])
    else:
        sys.exit(__doc__)

"""Measures Lyrebird against what projects really did later.
Usage: history.py replay <binary> [project...]   would `check --changed` have named the copy that needed the same edit?
       history.py estimates <binary>             estimated lines against what real merges removed

replay: a repeated edit is a template hunk made in one commit and made again, line for line, by a later commit in
another file that already had the old lines at the time of the first. It is named when `check --changed` at the first
commit lists that file. Ordinary commits are the last 200 up to the pin that edited a template. "Scripts only" leaves
out what was found through templates (names in <>).

estimates: merges.json entries with "merged" are real commits, their members the blocks of eight or more lines each
removed. The estimate adds up the groups `scan` found mostly in those blocks on the commit before; removed is lines
deleted less lines added in the commit's Vue, TypeScript and JavaScript files, tests apart.

Projects and pins come from bench/projects.tsv. History is cloned once into the benchmark cache."""

import json
import re
import statistics
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from queue import Queue

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "bench"))

import run

REPLAYED = ("koel", "solidtime", "pixelfed", "monica5")
SINCE = "2023-07-01"
ORDINARY = 200
WORKERS = 6
SHORTEST = 15
NOTHING = "no unchanged copies to look at\n"


def template_span(source):
    lines = source.split("\n")
    opens = [n for n, line in enumerate(lines, 1) if re.match(r"<template[ >]", line)]
    closes = [n for n, line in enumerate(lines, 1) if line.startswith("</template>")]
    if not opens or not closes:
        return None
    return opens[0], closes[-1]


def stripped(lines):
    return tuple(line.strip() for line in lines if line.strip())


def worth_counting(removed):
    """A closing tag on its own is edited the same way everywhere and says nothing about copies."""
    telling = [line for line in removed if not re.fullmatch(r"</[\w.-]+>|/?>", line)]
    return sum(map(len, telling)) >= SHORTEST


def template_edits(diff, old_sources):
    """{(old lines, new lines): files} for every hunk inside a template."""
    hunks, path, current = [], None, None
    for line in diff.split("\n"):
        if line.startswith("--- a/"):
            path, current = line[6:], None
        elif line.startswith("@@"):
            start, length = re.match(r"@@ -(\d+)(?:,(\d+))?", line).groups()
            current = (path, int(start), int(length or 1), [], [])
            hunks.append(current)
        elif current and line.startswith("-"):
            current[3].append(line[1:])
        elif current and line.startswith("+") and not line.startswith("+++ "):
            current[4].append(line[1:])
    edits = {}
    for path, start, length, old, new in hunks:
        span = template_span(old_sources.get(path, ""))
        if not span or start <= span[0] or start + length - 1 >= span[1]:
            continue
        removed, added = stripped(old), stripped(new)
        if removed != added and worth_counting(removed):
            edits.setdefault((removed, added), set()).add(path)
    return edits


def contains(source, wanted):
    lines = stripped(source.split("\n"))
    return any(lines[at : at + len(wanted)] == wanted for at in range(len(lines) - len(wanted) + 1))


def named(output, scripts_only):
    """The files `check --changed` says still hold old code."""
    files, markup = set(), False
    for line in output.split("\n"):
        unchanged = re.match(r"  unchanged \S+ [\d.]+ (.+?):\d+-\d+", line)
        if unchanged and not (scripts_only and markup):
            files.add(unchanged[1])
        elif line and not line.startswith(" "):
            markup = line.split(" ", 1)[-1].startswith("<")
    return files


def git(repo, *args):
    return run.run(["git", "-C", repo, *args], errors="replace")


def show(repo, commit, path):
    """The file as of a commit, or nothing when it did not exist."""
    if not git(repo, "ls-tree", "--name-only", commit, "--", path):
        return ""
    return git(repo, "show", f"{commit}:{path}")


def history(project):
    repo = run.CACHE / project["name"] / "history"
    with run.locked(f"{project['name']}-history"):
        if not repo.exists():
            run.log(f"cloning {project['name']} with its history")
            temporary = Path(f"{repo}.tmp")
            run.shutil.rmtree(temporary, ignore_errors=True)
            run.run(["git", "clone", "-q", "--filter=blob:limit=300k", project["repo"], temporary])
            temporary.rename(repo)
        if subprocess.run(["git", "-C", repo, "cat-file", "-e", f"{project['commit']}^{{commit}}"], capture_output=True).returncode:
            git(repo, "fetch", "-q", "origin", project["commit"])
    return repo


def commit_edits(repo, commit):
    diff = git(repo, "show", "-U0", "--no-renames", "--diff-filter=M", "--format=", commit, "--", "*.vue")
    paths = re.findall(r"^--- a/(.+)$", diff, re.M)
    return template_edits(diff, {path: show(repo, f"{commit}^", path) for path in paths})


def repeated(repo, commits, edits):
    """(first commit, file that got the same edit later) pairs. Commits are oldest first."""
    seen, pairs = {}, set()
    for commit in commits:
        for edit, files in edits[commit].items():
            for first, done in seen.get(edit, []):
                for path in sorted(files - done):
                    if contains(show(repo, first, path), edit[0]):
                        pairs.add((first, path))
            seen.setdefault(edit, []).append((commit, files))
    return pairs


def check_each(repo, binary, commits):
    """`check --changed` output for each commit, on a few worktrees at once."""
    trees = Queue()
    for n in range(WORKERS):
        tree = repo.parent / f"history-work-{n}"
        if not tree.exists():
            git(repo, "worktree", "prune")
            git(repo, "worktree", "add", "-q", "--detach", tree)
        trees.put(tree)

    def check(commit):
        tree = trees.get()
        try:
            git(tree, "checkout", "-q", "-f", commit)
            return run.run([binary, "check", f"--changed={commit}^", "--root", tree])
        finally:
            trees.put(tree)

    with ThreadPoolExecutor(WORKERS) as pool:
        return dict(zip(commits, pool.map(check, commits)))


def replay(binary, project):
    repo = history(project)
    commits = git(repo, "log", "--no-merges", f"--since={SINCE}", "--reverse", "--format=%H", project["commit"], "--", "*.vue").split()
    with ThreadPoolExecutor(WORKERS) as pool:
        edits = dict(zip(commits, pool.map(lambda commit: commit_edits(repo, commit), commits)))
    pairs = repeated(repo, commits, edits)
    ordinary = [commit for commit in reversed(commits) if edits[commit]][:ORDINARY]
    outputs = check_each(repo, binary, sorted({first for first, _ in pairs} | set(ordinary)))
    row = [project["name"]]
    for scripts_only in (True, False):
        row.append(f"{sum(path in named(outputs[first], scripts_only) for first, path in pairs)} of {len(pairs)}")
    lengths = [len(outputs[commit].splitlines()) for commit in ordinary if outputs[commit] != NOTHING]
    for scripts_only in (True, False):
        with_output = sum(bool(named(outputs[commit], scripts_only)) for commit in ordinary)
        row.append(f"{round(100 * with_output / len(ordinary))}%" if ordinary else "-")
    row.append(f"{statistics.median(lengths):.0f} lines" if lengths else "-")
    row.append(len(ordinary))
    return row


def inside(member, ranges):
    """Whether most of this copy is in code the commit removed."""
    lines = set(range(member["start"], member["end"] + 1))
    removed = {line for path, start, end in ranges if path == member["path"] for line in range(start, end + 1)}
    return len(lines & removed) * 2 >= len(lines)


def estimate(groups, ranges):
    """The removable lines of the groups that sit mostly in the removed code, each line counted for one group."""
    claimed, total = set(), 0
    for group in sorted(groups, key=lambda group: -group["removable"]):
        members = [member for member in group["members"] if inside(member, ranges)]
        if len(members) < 2 or len(members) * 2 < len(group["members"]):
            continue
        lines = {(member["path"], line) for member in members for line in range(member["start"], member["end"] + 1)}
        if len(lines - claimed) * 2 > len(lines):
            total += group["removable"]
            claimed |= lines
    return total


def net_removed(repo, before, after):
    code = ["*.vue", "*.ts", "*.js", ":!*.spec.*", ":!*.test.*", ":!tests"]
    counts = git(repo, "diff", "--numstat", "--no-renames", before, after, "--", *code)
    return sum(int(deleted) - int(added) for added, deleted, _ in (line.split("\t") for line in counts.splitlines()))


def estimates(binary):
    projects = run.load_projects()
    merges = json.loads((run.HERE / "merges.json").read_text())
    commits = {(entry["project"], entry["merged"]): entry for entry in merges if "merged" in entry}
    rows = [("project", "commit", "estimate", "removed")]
    close = total_estimate = total_removed = 0
    for (name, merged), entry in sorted(commits.items()):
        project = projects[name]
        folder = run.snapshot(project, entry["commit"]) / run.entry_folder(project, entry)
        guess = estimate(run.scan(binary, folder), entry["members"])
        actual = net_removed(history(project), entry["commit"], merged)
        rows.append((name, merged[:10], guess, actual))
        total_estimate += guess
        total_removed += actual
        close += abs(guess - actual) <= 0.3 * abs(actual)
    print(run.table(rows))
    print(f"{len(commits)} commits: estimated {total_estimate}, removed {total_removed}, {close} within 30%")


def main(argv):
    if len(argv) < 2 or argv[0] not in ("replay", "estimates"):
        print(__doc__, file=sys.stderr)
        return 2
    command, binary, *names = argv
    binary = str(Path(binary).resolve())
    if command == "estimates":
        estimates(binary)
        return 0
    projects = run.load_projects()
    rows = [("project", "named, scripts", "named, templates too", "output, scripts", "output, templates too", "usual", "ordinary commits")]
    for name in names or REPLAYED:
        rows.append(replay(binary, projects[name]))
    print(run.table(rows))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except run.CannotRun as error:
        print(f"history: {error}", file=sys.stderr)
        sys.exit(2)

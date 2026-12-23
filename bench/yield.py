#!/usr/bin/env python3
"""What do Lyrebird's suggestions yield? Applies them to pinned public projects and lets each project's own tests and
PHPStan judge the result. Usage: bench/yield.py <binary> [project...]      (weekly or on demand, not per change)
snipe-it gets every trait move `scan` suggests (spike/apply_traits.py), koel loses every method `unused` lists
(spike/delete_unused.py). Prints net lines, tests that passed before and no longer do, new PHPStan errors, and how
many moved methods the tests ran: a pass says little about the ones they did not.
Exits 0 when nothing broke, 1 when a test or PHPStan did, 2 when it could not run.

Project code runs only in Docker. A container gets one work folder and no host settings, and has the network only for
the first `composer install`. Git data stays outside the work folders, and the host edits only a copy that no
container has run in. Each run starts over: $BENCH_CACHE/yield/<project>/, where the logs and report.txt stay.
Needs git, python3 and Docker."""

import json
import os
import secrets
import shutil
import subprocess
import sys
import time
import xml.etree.ElementTree
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import run

sys.path.insert(0, str(run.SPIKE))
import delete_unused

IMAGE = "lyrebird-yield"
INSTALL = "composer install --no-interaction --no-progress --prefer-dist"
PHPSTAN = "vendor/bin/phpstan analyse --no-progress --memory-limit=2G --error-format=json > {out}"
# Both copies of a project run their tests at once, so each takes half the usual processes.
TESTS = "php artisan test --parallel --processes=5 --log-junit={out}"
PROJECTS = {
    "snipe-it": {
        "change": "traits",
        # As the project's own SQLite workflow does it.
        "setup": "cp .env.testing.example .env && cp .env.testing.example .env.testing"
        " && touch database/database.sqlite && php artisan passport:keys --force",
        "tests": "export DB_CONNECTION=sqlite LOG_CHANNEL=single && " + TESTS,
        "phpstan": PHPSTAN,
    },
    "koel": {"change": "unused", "setup": "true", "tests": TESTS, "phpstan": PHPSTAN},
}


def git(git_dir, tree, *args):
    """Git on a work folder whose data is elsewhere, so nothing inside the folder can configure it."""
    command = ["git", f"--git-dir={git_dir}", f"--work-tree={tree}", "-c", "core.excludesFile=/dev/null", *args]
    return run.run(command, env=git_environment(git_dir, tree))


def git_environment(git_dir, tree):
    mine = {"GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}
    return {**os.environ, **mine, "GIT_DIR": str(git_dir), "GIT_WORK_TREE": str(tree)}


def commit(git_dir, tree):
    git(git_dir, tree, "init", "-q")
    # vendor/ is copied in after this commit, and is not part of the change.
    (git_dir / "info").mkdir(exist_ok=True)
    (git_dir / "info" / "exclude").write_text("/vendor/\n")
    git(git_dir, tree, "add", "-A", "-f")
    git(git_dir, tree, "-c", "user.name=yield", "-c", "user.email=yield@localhost", "commit", "-q", "-m", "before")


def net_lines(git_dir, tree):
    git(git_dir, tree, "add", "-A")
    rows = git(git_dir, tree, "diff", "--cached", "--no-ext-diff", "--no-textconv", "--numstat", "HEAD")
    counts = [row.split("\t") for row in rows.splitlines()]
    return sum(int(added) - int(gone) for added, gone, _ in counts if added != "-")


def container_command(work, command, network=False):
    offline = [] if network else ["--network", "none"]
    return [
        "docker", "run", "--rm", "--user", f"{os.getuid()}:{os.getgid()}", "-v", f"{work}:/app", "-w", "/app",
        "-e", "HOME=/tmp", "-e", "COMPOSER_HOME=/tmp/composer", *offline, IMAGE,
        # A hung test would otherwise hang the whole run.
        "timeout", "3600", "sh", "-c", command,
    ]


def in_container(work, command, log, network=False):
    with open(log, "w") as handle:
        done = subprocess.run(container_command(work, command, network), stdout=handle, stderr=subprocess.STDOUT)
    # 125 and up is Docker itself failing, or the command not being there at all.
    if done.returncode >= 125:
        raise run.CannotRun(f"the container did not run, see {log}")
    return done.returncode


def result(work, command, name, read, execute):
    """Runs a command that writes a file, under a name no earlier run or project file can have."""
    out = f".yield-{secrets.token_hex(4)}-{name}"
    execute(work, command.format(out=out))
    return read(work / out)


def text_of(path):
    # A link out of the work folder would have the host read its own files.
    if path.is_symlink() or not path.is_file():
        return None
    return path.read_text(errors="replace")


def read_junit(path):
    """The names of the tests that passed, or None when there is no whole result."""
    text = text_of(path)
    if text is None:
        return None
    try:
        root = xml.etree.ElementTree.fromstring(text)
    except xml.etree.ElementTree.ParseError:
        return None
    passed = Counter()
    for case in root.iter("testcase"):
        if not any(child.tag in ("failure", "error", "skipped") for child in case):
            passed[f"{case.get('classname') or case.get('file')}::{case.get('name')}"] += 1
    return passed


def new_failures(before, after):
    return sorted((before - (after or Counter())).elements())


def read_phpstan(path):
    """Errors by file and message. Line numbers move with the code, so they do not count."""
    try:
        report = json.loads(text_of(path) or "")
    except json.JSONDecodeError:
        return None
    found = Counter(("", message) for message in report["errors"])
    # PHPStan writes an empty list, not an empty object, when no file has errors.
    for file, entry in dict(report["files"]).items():
        found.update((file, message["message"]) for message in entry["messages"])
    return found


def new_errors(before, after):
    if after is None:
        return Counter({("", "PHPStan gave no result"): 1})
    return after - before


def copy_tree(source, target):
    shutil.copytree(source, target, symlinks=True, ignore=shutil.ignore_patterns(".git"))


def install(work, log, network):
    if in_container(work, INSTALL, log, network) != 0:
        raise run.CannotRun(f"composer install failed, see {log}")


def change_traits(binary, git_dir, tree, project):
    """Returns what was done, in words, and how many methods were moved."""
    script = run.SPIKE / "apply_traits.py"
    command = [sys.executable, script, binary, tree / project["folders"][0], f"--git-dir={git_dir}"]
    command += [f"--work-tree={tree}", "--trace=/app/.yield-reached"]
    said = run.run(command, env=git_environment(git_dir, tree))
    traits, methods, skipped = (int(part.split()[0]) for part in said.split(", ")[:3])
    words = f"{traits} trait moves"
    if skipped:
        words += f", {skipped} skipped"
    return words, methods


def change_unused(binary, git_dir, tree, project):
    listed = run.run([binary, "unused", tree, "--json", "--all"], env=git_environment(git_dir, tree))
    gone, stayed = delete_unused.delete(tree, json.loads(listed)["items"])
    return f"{gone} deletions, {stayed} skipped", None


def change_patch(binary, git_dir, tree, project):
    git(git_dir, tree, "-C", str(tree), "apply", "--whitespace=nowarn", str(project["patch"]))
    return "agent patch", None


def checks(side, work, home, project):
    """One copy's tests and PHPStan, offline."""
    log = home / f"{side}-setup.log"
    if in_container(work, project["setup"], log) != 0:
        raise run.CannotRun(f"setting up the {side} copy failed, see {log}")
    found = []
    for check, name, read in (("tests", "junit.xml", read_junit), ("phpstan", "phpstan.json", read_phpstan)):
        execute = lambda folder, command, check=check: in_container(folder, command, home / f"{side}-{check}.log")
        found.append(result(work, project[check], name, read, execute))
    return found


def judge(binary, project):
    home = run.CACHE / "yield" / project.get("home", project["name"])
    shutil.rmtree(home, ignore_errors=True)
    home.mkdir(parents=True)
    source, base, changed, git_dir = run.checkout(project), home / "base", home / "changed", home / "changed.git"
    copy_tree(source, base)
    copy_tree(source, changed)
    commit(git_dir, changed)
    run.log(f"{project['name']}: installing")
    install(base, home / "base-install.log", network=True)
    if (base / "vendor").is_symlink() or not (base / "vendor").is_dir():
        raise run.CannotRun(f"composer install left no vendor folder, see {home / 'base-install.log'}")
    # `unused` learns what the framework calls from vendor/, so the copy needs it before it is changed.
    copy_tree(base / "vendor", changed / "vendor")
    change = {"traits": change_traits, "unused": change_unused, "patch": change_patch}[project["change"]]
    words, moved = change(binary, git_dir, changed, project)
    net = net_lines(git_dir, changed)
    install(changed, home / "changed-install.log", network=False)
    run.log(f"{project['name']}: testing both copies")
    with ThreadPoolExecutor(2) as pool:
        sides = [pool.submit(checks, side, work, home, project) for side, work in (("base", base), ("changed", changed))]
        (tests, errors), (new_tests, new_found) = [side.result() for side in sides]
    if not tests:
        raise run.CannotRun(f"no test passed before the change, see {home / 'base-tests.log'}")
    if errors is None:
        raise run.CannotRun(f"PHPStan gave no result before the change, see {home / 'base-phpstan.log'}")
    broken, added = new_failures(tests, new_tests), new_errors(errors, new_found)
    reached = "-"
    if moved is not None:
        ran = set((text_of(changed / ".yield-reached") or "").split())
        reached = f"{len(ran)} of {moved}"
    details = [f"newly failing: {name}" for name in broken]
    details += [f"new PHPStan error ({count}): {file}: {message}" for (file, message), count in sorted(added.items())]
    (home / "report.txt").write_text("".join(f"{line}\n" for line in [words, f"net lines {net}", *details]))
    return {
        "project": project["name"],
        "change": words,
        "net": str(net),
        "tests": f"{len(broken)} of {sum(tests.values())}",
        "phpstan": str(sum(added.values())),
        "reached": reached,
        "broke": bool(broken or added),
        "details": home / "report.txt",
    }


COLUMNS = {
    "project": "project",
    "change": "change",
    "net": "net lines",
    "tests": "tests broken",
    "phpstan": "new PHPStan",
    "reached": "methods run",
}


def table(rows):
    lines = [COLUMNS, *rows]
    widths = {column: max(len(row[column]) for row in lines) for column in COLUMNS}
    out = ["  ".join(row[column].ljust(widths[column]) for column in COLUMNS).rstrip() for row in lines]
    out += [f"{row['project']} broke, see {row['details']}" for row in rows if row["broke"]]
    return "\n".join(out)


def main(argv):
    started = time.time()
    if not argv or argv[0].startswith("-") or not set(argv[1:]) <= set(PROJECTS):
        print(__doc__, file=sys.stderr)
        return 2
    binary = str(Path(argv[0]).resolve())
    names = argv[1:] or list(PROJECTS)
    run.run(["docker", "build", "-q", "-t", IMAGE, "-"], input=(run.HERE / "yield.Dockerfile").read_text())
    pinned = run.load_projects()
    rows = []
    for name in names:
        with run.locked(f"yield-{name}"):
            rows.append(judge(binary, {**pinned[name], **PROJECTS[name]}))
    print(table(rows))
    run.log(f"{time.time() - started:.0f}s")
    return int(any(row["broke"] for row in rows))


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except (run.CannotRun, OSError) as error:
        print(f"yield: {error}", file=sys.stderr)
        sys.exit(2)

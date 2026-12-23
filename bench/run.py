#!/usr/bin/env python3
"""Did a change to Lyrebird help or hurt? Runs the old and the new binary over pinned public projects and prints what differs.
Usage: bench/run.py [--quick] <old binary> <new binary>
       bench/run.py --recall <binary>              planted-copy recall project by project
       bench/run.py [--quick] --review <binary>    write the groups nobody has judged yet to a file for a judge to read
       bench/run.py --record <verdicts file>       add the judge's verdicts to labels.json
       bench/run.py --freeze <binary>              keep only the frozen merges this binary finds (run on main when the list changes)
--quick runs the projects marked quick in projects.tsv. A comparison also scores the top of `scan` and its (unused)
marks against the hand labels in labels.json (see LABELS.md). Those never fail a run.
Exits 0 when nothing got worse, 1 when planted-copy recall dropped or a frozen merge went missing, 2 when it could not run.
Cache: $BENCH_CACHE, default ~/.cache/lyrebird-bench. About 4.5 GB (mostly Nextcloud), about 4 minutes to fill the first time.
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
SNAPSHOT = "2"  # bump when what a snapshot holds changes
LEVELS = ("exact", "similar", "related")
TOP = 10
# How many differences `differs` shows at most (report.rs).
DIFFERENCES_SHOWN = 3
TOP_TEMPLATES = 5
TEMPLATE_KINDS = ("elements", "siblings", "components")
PLANTERS = {"php": "plant.php", "vue": "plant_vue.py", "ts": "plant_ts.py"}
TUNED = ("solidtime", "koel")
FEWEST_PLANTED = 50
BATCH = 40
EXCERPT = 40
VERDICTS = {"top": ("act", "not"), "unused": ("right", "wrong")}
# Single runs of a binary go here. Projects wait on it from their own threads, so nothing in it may submit to it.
RUNS = ThreadPoolExecutor(max_workers=os.cpu_count() or 1)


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


def parse_projects(text):
    projects = {}
    for line in text.splitlines():
        if line.startswith("#") or not line.strip():
            continue
        name, repo, commit, folders, planted, tier = line.split("\t")
        projects[name] = {
            "name": name,
            "repo": repo,
            "commit": commit,
            "folders": folders.split(","),
            "planted": [] if planted == "-" else [part.split(":") for part in planted.split(",")],
            "tier": tier,
        }
    return projects


def load_projects():
    return parse_projects((HERE / "projects.tsv").read_text())


def select(projects, quick):
    return {name: project for name, project in projects.items() if not quick or project["tier"] == "quick"}


@contextlib.contextmanager
def locked(name):
    CACHE.mkdir(parents=True, exist_ok=True)
    with open(CACHE / f"{name}.lock", "w") as handle:
        fcntl.flock(handle, fcntl.LOCK_EX)
        yield


def snapshot_path(project, commit):
    contents = hashlib.sha256(f"{SNAPSHOT}{','.join(project['folders'])}".encode()).hexdigest()[:4]
    return CACHE / project["name"] / f"{commit[:12]}-{contents}"


def snapshot(project, commit):
    """The project's scanned folders as of one commit, fetched without history or unrelated files."""
    target = snapshot_path(project, commit)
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
    # A package's export-ignore drops its front end from releases; the benchmark wants the source as it is.
    (repo / "info").mkdir(exist_ok=True)
    (repo / "info" / "attributes").write_text("* -export-ignore -export-subst\n")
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
    script = SPIKE / PLANTERS[kind]
    key = hashlib.sha256(f"{script.read_bytes().decode()}{PARSER_VERSION}{source.name}{folder}".encode()).hexdigest()[:10]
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


def entry_folder(project, merge):
    return merge.get("folder", project["folders"][0])


def check_entry(merge, folder, pinned):
    """An entry pointing at nothing would read as a miss forever, so it stops the run instead."""
    if len(merge["members"]) == 1 and merge["commit"] != pinned:
        raise CannotRun(f"merges.json: a one-member entry asks `unused`, which needs the pinned commit: {merge['members'][0]}")
    for path, start, end in merge["members"]:
        file = folder / path
        if not file.is_file() or not 1 <= start <= end <= len(file.read_bytes().splitlines()):
            raise CannotRun(f"merges.json: no {path}:{start}-{end} in {merge['project']} at {merge['commit'][:10]}")


def check_merges(project, merges, binaries):
    """For each frozen merge: is the group that was later merged still found, in the code as it stood just before?
    An entry with one member is code that `unused` should list."""
    found = [[False] * len(merges) for _ in binaries]
    scans = {}
    for at, merge in enumerate(merges):
        folder = snapshot(project, merge["commit"]) / entry_folder(project, merge)
        check_entry(merge, folder, project["commit"])
        for which, binary in enumerate(binaries):
            if len(merge["members"]) == 1:
                tree = checkout(project) / entry_folder(project, merge)
                items = json.loads(run([binary, "unused", tree, "--json", "--all"]))["items"]
                found[which][at] = any(overlaps(item, merge["members"][0]) for item in items)
                continue
            if (which, folder) not in scans:
                scans[which, folder] = scan(binary, folder)
            found[which][at] = merge_found(scans[which, folder], merge)
    return found


def score_merges(merges, old, new):
    """A known miss never fails a run, unless the old binary finds it and the new one does not."""
    score = {"failures": [], "missed": [], "learned": []}
    for merge, before, after in zip(merges, old, new):
        lost = before and not after
        if lost or (not after and "miss" not in merge):
            score["failures"].append(merge)
        if "miss" in merge:
            score["learned" if after else "missed"].append(merge)
    return score


def frozen(merges, found):
    return [merge for merge, ok in zip(merges, found) if ok or "miss" in merge]


def compare(project, old, new):
    source = snapshot(project, project["commit"])

    def one(folder):
        return run(["python3", "-I", SPIKE / "compare_builds.py", old, new, source / folder])

    out = "".join(RUNS.map(one, project["folders"]))
    return out.replace(f"{source}/", f"{project['name']}/")


def listed(groups):
    """The groups default `scan` lists, in its order."""
    listable = (group for group in groups if not group.get("apart"))
    return [group for group in listable if group["tier"] == "related" or group["removable"] > 0]


def template_groups(groups):
    return [group for group in listed(groups) if group["kind"] in TEMPLATE_KINDS][:TOP_TEMPLATES]


def top_groups(groups):
    return listed(groups)[:TOP]


def member_key(member):
    return member["path"], member["name"], member["end"] - member["start"] + 1


def find_label(group, labels):
    return match_label(map(member_key, group["members"]), labels)


def match_label(keys, labels):
    """The label sharing at least two members and half of the smaller side, by file, name and size. Never by rank."""
    mine = Counter(keys)
    best, best_score = None, 0
    for label in labels:
        wanted = Counter(map(tuple, label[3]))
        shared = sum((mine & wanted).values())
        if shared >= 2 and shared * 2 >= min(sum(mine.values()), sum(wanted.values())):
            score = shared / sum((mine | wanted).values())
            if score > best_score:
                best, best_score = label, score
    return best


def many_valued(groups):
    """Listed value-only function groups whose `differs` is full, so they may take more than three values."""
    return [
        group
        for group in listed(groups)
        if group["kind"] == "functions" and group["similarity"] == 1 and len(group["differs"].split("; ")) >= DIFFERENCES_SHOWN
    ]


def marked(groups):
    """Which groups and which members `scan` marks (unused)."""
    some = [group for group in groups if any(member.get("unused") for member in group["members"])]
    return len(some), {(member["path"], member["name"]) for group in some for member in group["members"] if member.get("unused")}


def review_id(kind, entry):
    return hashlib.sha256(json.dumps([kind, entry]).encode()).hexdigest()[:10]


def unjudged(project, groups, labels):
    """What a judge has not seen: groups in the top of `scan` or of its templates, and (unused) marks."""
    mine = [label for label in labels["top"] if label[0] == project]
    items, chosen = [], []
    for group in top_groups(groups) + template_groups(groups):
        if group not in chosen and not find_label(group, mine):
            chosen.append(group)
            entry = [project, None, group["kind"], sorted(map(list, map(member_key, group["members"]))), None]
            items.append({"type": "top", "project": project, "entry": entry, "group": group})
    seen = {(path, name) for of, path, name, _, _ in labels["unused"] if of == project}
    for group in groups:
        for member in group["members"]:
            if member.get("unused") and (member["path"], member["name"]) not in seen:
                seen.add((member["path"], member["name"]))
                entry = [project, member["path"], member["name"], None, None]
                items.append({"type": "unused", "project": project, "entry": entry, "member": member})
    return items


def excerpt(root, member):
    lines = (root / member["path"]).read_text(errors="replace").split("\n")[member["start"] - 1 : member["end"]]
    shown = lines[:EXCERPT]
    if len(lines) > EXCERPT:
        shown.append(f"... {len(lines) - EXCERPT} more lines")
    return [f"### {place(member)}", "```", *shown, "```"]


def place(member):
    return f"{member['path']}:{member['start']}-{member['end']} {member['name']}".rstrip()


def spread(members):
    """First, middle and last by place, the same choice every time."""
    ordered = sorted(members, key=lambda member: (member["path"], member["start"]))
    if len(ordered) <= 3:
        return ordered
    return [ordered[0], ordered[len(ordered) // 2], ordered[-1]]


def render_group(item, root):
    group, members = item["group"], item["group"]["members"]
    facts = f"{group['kind']}, {len(members)} copies, ~{group['removable']} removable lines, {group['differs'][:160]}"
    places = [place(member) for member in members[:12]]
    if len(members) > 12:
        places.append(f"+{len(members) - 12} more")
    lines = [facts, "All copies: " + "; ".join(places)]
    for member in spread(members):
        lines += excerpt(root, member)
    return lines


def component_of(path):
    """A Vue file's component: its name, or its folder's for `index.vue`."""
    file = Path(path)
    if file.stem == "index" and file.parent.name:
        return file.parent.name
    return file.stem


def render_unused(item, root):
    member = item["member"]
    name = member["name"].split("::")[-1]
    spellings = [name]
    intro = []
    # Everything in a Vue file is marked because its component is, so that is what to look for.
    if member["path"].endswith(".vue"):
        name = component_of(member["path"])
        spellings = [name, re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "-", name).lower()]
        intro = [f"Marked because it is inside the component `{name}`: right means nothing refers to that component."]
    patterns = [option for spelling in spellings for option in ("-e", spelling)]
    command = ["git", "-C", str(root), "grep", "--no-index", "-n", "-w", "-F", *patterns]
    done = subprocess.run(command, capture_output=True, text=True, errors="replace")
    if done.returncode > 1:
        raise CannotRun(f"git grep {name} failed: {done.stderr.strip()}")
    hits = sorted(done.stdout.splitlines())
    written = [f"Lines naming `{name}` ({len(hits)}):", *(hit[:160] for hit in hits[:8])]
    return [*intro, *excerpt(root, member), *written]


def render_review(items, roots, rule, cap=BATCH):
    """The one file a judge reads, and what --record needs to turn their answers into labels."""
    out = [
        "Judge each item below from this file alone. Answer one line per item: id<TAB>verdict<TAB>one-sentence reason.",
        "A `group` takes act or not, by the rule. An `unused` item takes right (nothing refers to it) or wrong.",
        "",
        rule.strip(),
    ]
    pending = {}
    for item in items[:cap]:
        key = review_id(item["type"], item["entry"])
        pending[key] = {"type": item["type"], "entry": item["entry"]}
        render = {"top": render_group, "unused": render_unused}[item["type"]]
        label = {"top": "group", "unused": "unused"}[item["type"]]
        out += ["", f"## {key} {label} in {item['project']}", *render(item, roots[item["project"]])]
    if len(items) > cap:
        out += ["", f"{len(items) - cap} more items remain: record these, then run --review again."]
    return "\n".join(out) + "\n", pending


def already_labelled(item, labels):
    entry = item["entry"]
    if item["type"] == "top":
        return match_label(map(tuple, entry[3]), [label for label in labels["top"] if label[0] == entry[0]])
    return any(label[:3] == entry[:3] for label in labels["unused"])


def record(verdicts, pending, labels):
    """The labels with every verdict added, or nothing at all when one line is wrong."""
    added = {"top": [], "unused": []}
    seen = set()
    for line in verdicts.splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) != 3 or not parts[2].strip():
            raise CannotRun(f"record: want id<TAB>verdict<TAB>reason, got: {line!r}")
        key, verdict, reason = parts
        if key not in pending:
            raise CannotRun(f"record: {key} is not in the last review file")
        item = pending[key]
        if key in seen or already_labelled(item, labels):
            raise CannotRun(f"record: {key} is already judged")
        if verdict not in VERDICTS[item["type"]]:
            raise CannotRun(f"record: {key} takes {' or '.join(VERDICTS[item['type']])}, not {verdict!r}")
        seen.add(key)
        entry = list(item["entry"])
        entry[1 if item["type"] == "top" else 3] = verdict
        entry[4] = reason.strip()
        added[item["type"]].append(entry)
    return {kind: labels[kind] + added[kind] for kind in ("top", "unused")}


def dump_labels(labels):
    """One label to a line, so a diff shows what was judged."""
    body = {
        kind: ",\n".join(json.dumps(label, separators=(",", ":"), ensure_ascii=False) for label in labels[kind])
        for kind in ("top", "unused")
    }
    return f'{{"top":[\n{body["top"]}\n],"unused":[\n{body["unused"]}\n]}}\n'


def judging_rule():
    text = (HERE / "LABELS.md").read_text()
    return "## The rule" + text.split("## The rule")[1].split("\n## ")[0]


def listed_scan(binary, tree):
    return json.loads(run([binary, "scan", tree, "--json"]))["groups"]


def review(projects, binary):
    labels = json.loads((HERE / "labels.json").read_text())

    def job(project):
        tree = checkout(project)
        return tree, unjudged(project["name"], listed_scan(binary, tree), labels)

    results = in_parallel(job, projects)
    items = [item for _, of in results.values() for item in of]
    folder = CACHE / "review"
    folder.mkdir(parents=True, exist_ok=True)
    if not items:
        print("nothing to judge")
        return
    text, pending = render_review(items, {name: tree for name, (tree, _) in results.items()}, judging_rule())
    (folder / "review.md").write_text(text)
    (folder / "review.json").write_text(json.dumps(pending))
    print(f"{len(pending)} of {len(items)} unjudged items, ~{len(text) // 4} tokens: {folder / 'review.md'}")


def record_file(path):
    pending = CACHE / "review" / "review.json"
    if not pending.exists():
        raise CannotRun("record: run --review first")
    labels = json.loads((HERE / "labels.json").read_text())
    updated = record(Path(path).read_text(), json.loads(pending.read_text()), labels)
    (HERE / "labels.json").write_text(dump_labels(updated))
    print(f"recorded {sum(len(updated[kind]) - len(labels[kind]) for kind in updated)} verdicts")


def planted_count(directory):
    return len(list(next(iter(sorted(directory.iterdir()))).glob("o_*")))


def project_job(project, merges, binaries):
    source = snapshot(project, project["commit"])
    result = {"recall": {}, "merges": None, "compare": None, "scans": None}
    scans, recalls = [], {}
    if len(binaries) == 2:
        tree = checkout(project)
        scans = [RUNS.submit(listed_scan, binary, tree) for binary in binaries]
    for kind, folder in project["planted"]:
        directory = planted(project, kind, folder, source)
        if planted_count(directory) >= FEWEST_PLANTED:
            recalls[kind] = [RUNS.submit(recall, binary, directory) for binary in binaries]
    if len(binaries) == 2:
        result["compare"] = compare(project, *binaries)
        result["scans"] = [scan.result() for scan in scans]
    result["recall"] = {kind: [one.result() for one in pair] for kind, pair in recalls.items()}
    if merges:
        result["merges"] = check_merges(project, merges, binaries)
    return result


def in_parallel(job, projects):
    with ThreadPoolExecutor(max_workers=min(8, os.cpu_count() or 1)) as pool:
        futures = {name: pool.submit(job, project) for name, project in projects.items()}
        return {name: future.result() for name, future in futures.items()}


def run_all(projects, merges, binaries):
    autoloader()

    def job(project):
        return project_job(project, [merge for merge in merges if merge["project"] == project["name"]], binaries)

    return in_parallel(job, projects)


def write_merges(merges):
    lines = [json.dumps(merge, separators=(",", ":")) for merge in merges]
    (HERE / "merges.json").write_text("[\n" + ",\n".join(lines) + "\n]\n")


def freeze(binary):
    projects = load_projects()
    merges = json.loads((HERE / "merges.json").read_text())
    autoloader()

    def job(project):
        mine = [merge for merge in merges if merge["project"] == project["name"]]
        return mine, check_merges(project, mine, [binary])[0]

    results = in_parallel(job, projects)
    ok = {id(merge): found for mine, flags in results.values() for merge, found in zip(mine, flags)}
    kept = frozen(merges, [ok[id(merge)] for merge in merges])
    write_merges(kept)
    print(f"froze {len(kept)} of {len(merges)} entries")


def table(rows):
    widths = [max(len(str(row[i])) for row in rows) for i in range(len(rows[0]))]
    return "\n".join("  ".join(str(cell).ljust(width) for cell, width in zip(row, widths)).rstrip() for row in rows)


COMPARED = re.compile(r"^(\S+) (\w+): (\d+) code groups, (\d+) lost, (\d+) added, (\d+) now part of a component, (.+?); markup (\d+ -> \d+)$")


def changed_rows(lines):
    """Only the folders and levels where something moved."""
    rows = []
    for line in lines:
        row = COMPARED.match(line).groups()
        before, after = row[7].split(" -> ")
        if row[3:6] != ("0", "0", "0") or row[6] != "same order" or before != after:
            rows.append(row)
    return rows


def entry_line(merge):
    path, start, end = merge["members"][0]
    more = f" and {len(merge['members']) - 1} more" if len(merge["members"]) > 1 else ""
    return f"{merge['project']} at {merge['commit'][:10]} {path}:{start}-{end}{more}"


def report_recall(projects, results):
    failures, totals = [], {}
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
    print("\nPlanted copies found, old -> new")
    print(table(rows))
    return failures


def report_merges(projects, merges, results):
    failures, missed, learned = [], [], []
    rows = [("project", "frozen", "old", "new", "known misses found")]
    for name in projects:
        mine = [merge for merge in merges if merge["project"] == name]
        if not mine:
            continue
        old, new = results[name]["merges"]
        score = score_merges(mine, old, new)
        kept = [at for at, merge in enumerate(mine) if "miss" not in merge]
        misses = len(mine) - len(kept)
        rows.append((name, len(kept), sum(old[at] for at in kept), sum(new[at] for at in kept), f"{len(score['learned'])} of {misses}"))
        failures += [f"missing: {entry_line(merge)}" for merge in score["failures"]]
        missed += [f"{merge['miss']}: {entry_line(merge)}" for merge in score["missed"]]
        learned += [f"{merge['miss']}: {entry_line(merge)}" for merge in score["learned"]]
    print("\nFrozen real merges still found")
    print(table(rows))
    for title, lines in (("Known misses, still missed", missed), ("Now found, drop their \"miss\" in merges.json", learned)):
        if lines:
            print(f"{title}:")
            print("\n".join(f"  {line}" for line in lines))
    return failures


def report(projects, merges, results, tier):
    print(f"{tier} tier, {len(projects)} projects")
    lines = [line for name in projects for line in results[name]["compare"].splitlines()]
    moved = changed_rows(lines)
    print(f"\nGroups, old -> new (lost and added groups are for reading; they do not fail the run): {len(lines) - len(moved)} of {len(lines)} folder levels unchanged")
    if moved:
        print(table([("folder", "level", "groups", "lost", "added", "in component", "order", "markup"), *moved]))
    failures = report_recall(projects, results)
    failures += report_merges(projects, merges, results)
    report_labels(projects, results, json.loads((HERE / "labels.json").read_text()))

    print("\n" + ("FAIL" if failures else "PASS"))
    for failure in failures:
        print(f"  {failure}")
    return 1 if failures else 0


def report_recall_by_project(projects, binary):
    """For the figures in README.md and docs/plan.md."""
    autoloader()

    def job(project):
        source = snapshot(project, project["commit"])
        found = {}
        for kind, folder in project["planted"]:
            directory = planted(project, kind, folder, source)
            count = planted_count(directory)
            found[kind] = (count, recall(binary, directory) if count >= FEWEST_PLANTED else {})
        return found

    results = in_parallel(job, projects)
    for kind in PLANTERS:
        names = [name for name in projects if kind in results[name]]
        enough = [name for name in names if results[name][kind][0] >= FEWEST_PLANTED]
        if not enough:
            continue
        share = {name: {edit: round(100 * found / total) for edit, (found, total) in results[name][kind][1].items() if total} for name in enough}
        edits = sorted(share[enough[0]])
        print(f"\n{kind}: % of planted copies found (copies planted)")
        rows = [("edit", "tuned", "held back", *(f"{name} ({results[name][kind][0]})" for name in enough))]
        for edit in edits:
            ranges = []
            for tuned in (True, False):
                values = [share[name][edit] for name in enough if (name in TUNED) == tuned and edit in share[name]]
                ranges.append(f"{min(values)}-{max(values)}" if values else "-")
            rows.append((edit, *ranges, *(share[name].get(edit, "-") for name in enough)))
        print(table(rows))
        few = [f"{name} ({results[name][kind][0]})" for name in names if name not in enough]
        if few:
            print(f"left out, fewer than {FEWEST_PLANTED} to plant: {', '.join(few)}")


def describe(group):
    first = group["members"][0]
    more = f" and {len(group['members']) - 1} more" if len(group["members"]) > 1 else ""
    return f"{group['kind']} {first['path']}:{first['start']}-{first['end']} {first['name']}".rstrip() + more


def report_templates(projects, results, labels):
    rows = [("project", "act", "not", "unread", "precision")]
    totals = [Counter(), Counter()]
    for name in projects:
        mine = [label for label in labels if label[0] == name]
        tops = [template_groups(groups) for groups in results[name]["scans"]]
        old, new = [Counter((find_label(group, mine) or [None, "unread"])[1] for group in top) for top in tops]
        if old or new:
            totals[0] += old
            totals[1] += new
            rows.append(score_row(name, old, new))
    if len(rows) > 1:
        print(f"\nTop {TOP_TEMPLATES} template groups against the same labels, old -> new")
        print(table([*rows, score_row("all", *totals)]))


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
    report_many_valued(projects, results, labels["top"])
    report_templates(projects, results, labels["top"])
    report_marks(projects, results, labels["unused"])


def report_many_valued(projects, results, labels):
    count = Counter()
    for name in projects:
        mine = [label for label in labels if label[0] == name]
        for group in many_valued(results[name]["scans"][1]):
            label = find_label(group, mine)
            count[label[1] if label else "unread"] += 1
    print(
        f"\nValue-only function groups with {DIFFERENCES_SHOWN} or more differences, still listed: "
        f"{sum(count.values())} ({count['act']} act, {count['not']} not, {count['unread']} unread)"
    )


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
    for line in unread[:TOP]:
        print(f"  {line}")
    if len(unread) > TOP:
        print(f"  and {len(unread) - TOP} more: run --review")


def main(argv):
    started = time.time()
    quick = "--quick" in argv
    argv = [arg for arg in argv if arg != "--quick"]
    if argv[:1] == ["--record"] and len(argv) == 2:
        record_file(argv[1])
        return 0
    projects = select(load_projects(), quick)
    single = {
        "--freeze": freeze,
        "--review": lambda binary: review(projects, binary),
        "--recall": lambda binary: report_recall_by_project(projects, binary),
    }
    if len(argv) == 2 and argv[0] in single:
        single[argv[0]](str(Path(argv[1]).resolve()))
        log(f"{time.time() - started:.0f}s")
        return 0
    if len(argv) != 2 or argv[0].startswith("-"):
        print(__doc__, file=sys.stderr)
        return 2
    binaries = [str(Path(binary).resolve()) for binary in argv]
    merges = [merge for merge in json.loads((HERE / "merges.json").read_text()) if merge["project"] in projects]
    results = run_all(projects, merges, binaries)
    code = report(projects, merges, results, "quick" if quick else "full")
    log(f"{time.time() - started:.0f}s")
    return code


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except CannotRun as error:
        print(f"bench: {error}", file=sys.stderr)
        sys.exit(2)

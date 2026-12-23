#!/usr/bin/env python3
"""Does an agent that has `lyrebird check` reuse more code? Runs `claude -p` on fixed feature requests.

  agent_reuse.py run --budget-usd N [--tasks id,id] [--arms A,B,C] [--reps 3] [--jobs 3] [--max-runs N]
  agent_reuse.py report [--results DIR]

Arms: A no tool. B told about `lyrebird check` in its system prompt. C is arm A plus one follow-up message
that hands back `check` output for the finished work (skipped, and equal to A, when check says nothing).
Tasks are in agent_reuse_tasks.json (or the file in spike/ named by LYREBIRD_AGENT_TASKS) and were written before any run. Each run gets a fresh clone of the pinned
project, the same model, and the same tools. Results are kept under LYREBIRD_AGENT_RUNS (default
/tmp/lyrebird-agent-runs, and never under the home folder, whose instruction files a clone there would load):
runs/ holds the throwaway clones, results/ one folder per run.
The binary is copied from LYREBIRD_BIN (default target/release/lyrebird) so a rebuild cannot change a batch."""

import argparse
import concurrent.futures
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
BASE = os.path.realpath(os.path.expanduser(os.environ.get("LYREBIRD_AGENT_RUNS", "/tmp/lyrebird-agent-runs")))
HOME = os.path.realpath(os.path.expanduser("~"))
CLONES = os.path.expanduser(os.environ.get("LYREBIRD_CORPUS_DIR", "~/.cache/lyrebird-corpus"))
MODEL = os.environ.get("LYREBIRD_AGENT_MODEL", "claude-sonnet-5-5")
SPEC = json.load(open(os.path.join(HERE, os.environ.get("LYREBIRD_AGENT_TASKS", "agent_reuse_tasks.json"))))
CODE = (".php", ".ts", ".tsx", ".js", ".mjs", ".cjs", ".jsx", ".vue")
BASH_BASE = ["php -l *", "git diff*", "git status*", "ls*"]
RUN_TIMEOUT = 1200
LEVELS = ("exact", "similar", "related")
USES_TOOL = re.compile(r"(?:^|[;&|(]\s*)lyrebird\s+(?:check|scan|unused|compare)\b")


def run(args, cwd=None, env=None, stdin=None, timeout=None):
    done = subprocess.run(args, cwd=cwd, env=env, input=stdin, capture_output=True, text=True, timeout=timeout)
    return done.stdout + (done.stderr if done.returncode else "")


def prepare_binary():
    target = os.path.join(BASE, "bin")
    os.makedirs(target, exist_ok=True)
    source = os.path.expanduser(os.environ.get("LYREBIRD_BIN", os.path.join(ROOT, "target/release/lyrebird")))
    shutil.copy2(source, os.path.join(target, "lyrebird"))
    return target


def ensure_project():
    project = SPEC["project"]
    path = os.path.join(CLONES, project["name"])
    if not os.path.isdir(path):
        os.makedirs(path)
        run(["git", "init", "-q"], cwd=path)
        run(["git", "remote", "add", "origin", project["url"]], cwd=path)
        run(["git", "fetch", "-q", "--depth", "1", "origin", project["commit"]], cwd=path)
        run(["git", "checkout", "-q", "FETCH_HEAD"], cwd=path)
    head = run(["git", "rev-parse", "HEAD"], cwd=path).strip()
    if head != project["commit"]:
        sys.exit(f"{path} is at {head}, expected {project['commit']}")
    return path


def claude(prompt, cwd, env, arm, resume=None, outfile=None):
    allowed = BASH_BASE + (["lyrebird *"] if arm == "B" else [])
    command = [
        "claude", "-p", "--model", MODEL, "--setting-sources", "project", "--disable-slash-commands",
        "--strict-mcp-config", "--tools", "Read,Grep,Glob,Edit,Write,Bash", "--permission-mode", "acceptEdits",
        "--max-budget-usd", "1", "--output-format", "stream-json", "--verbose",
    ]
    for pattern in allowed:
        command += ["--allowedTools", f"Bash({pattern})"]
    if resume:
        command += ["--resume", resume]
    if arm == "B" and not resume:
        command += ["--append-system-prompt", SPEC["arm_b_prompt"]]
    started = time.time()
    try:
        out = subprocess.run(command, cwd=cwd, env=env, input=prompt, capture_output=True, text=True, timeout=RUN_TIMEOUT).stdout
    except subprocess.TimeoutExpired as expired:
        out = (expired.stdout or b"").decode() if isinstance(expired.stdout, bytes) else (expired.stdout or "")
    with open(outfile, "w") as file:
        file.write(out)
    return parse_events(out, time.time() - started)


def parse_events(text, wall):
    events = []
    for line in text.splitlines():
        try:
            events.append(json.loads(line))
        except ValueError:
            continue
    tools, calls, results = {}, [], {}
    session, final = None, {}
    for event in events:
        session = event.get("session_id", session)
        if event.get("type") == "result":
            final = event
        message = event.get("message")
        content = message.get("content") if isinstance(message, dict) else None
        for block in content if isinstance(content, list) else []:
            if not isinstance(block, dict):
                continue
            if block.get("type") == "tool_use":
                calls.append(block)
            if block.get("type") == "tool_result":
                content = block.get("content")
                if isinstance(content, list):
                    content = "".join(part.get("text", "") for part in content)
                results[block.get("tool_use_id")] = str(content)
    commands = [c["input"].get("command", "") for c in calls if c["name"] == "Bash"]
    lyrebird = [(c["input"].get("command", ""), results.get(c["id"], "")) for c in calls if c["name"] == "Bash" and USES_TOOL.search(c["input"].get("command", ""))]
    last = max((i for i, c in enumerate(calls) if c["name"] == "Bash" and USES_TOOL.search(c["input"].get("command", ""))), default=None)
    edits_after = sum(1 for c in calls[last + 1:] if c["name"] in ("Edit", "Write")) if last is not None else None
    for call in calls:
        tools[call["name"]] = tools.get(call["name"], 0) + 1
    return {
        "session": session, "cost": final.get("total_cost_usd", 0), "seconds": round(wall, 1),
        "turns": final.get("num_turns", 0), "ok": final.get("subtype") == "success",
        "output_tokens": (final.get("usage") or {}).get("output_tokens", 0),
        "tool_calls": tools, "denied": len(final.get("permission_denials") or []), "bash": commands,
        "denied_commands": [(d.get("tool_input") or {}).get("command") or d.get("tool_name", "?") for d in final.get("permission_denials") or []],
        "edits_after_check": edits_after,
        "lyrebird_calls": [{"command": c, "output_chars": len(o), "output": o[:4000]} for c, o in lyrebird],
        "summary": final.get("result", ""),
    }


def added_lines(root):
    run(["git", "add", "-A"], cwd=root)
    patch = run(["git", "diff", "--cached", "HEAD", "-U0"], cwd=root)
    return parse_patch(patch), patch


def parse_patch(patch):
    files, current = {}, None
    for line in patch.splitlines():
        if line.startswith("+++ "):
            current = line[6:] if line.startswith("+++ b/") else None
            if current:
                files[current] = []
        hunk = re.match(r"@@ -\S+ \+(\d+)(?:,(\d+))? @@", line)
        if hunk and current:
            start, count = int(hunk.group(1)), int(hunk.group(2) or 1)
            files[current] += range(start, start + count)
    return files


def parse_check(text):
    """Best match level of each checked function, and the statement runs it sits in: ({(file, start, end): level}, [(file, start, end)])."""
    found, runs, current, in_runs = {}, [], None, False
    for line in text.splitlines():
        if line.startswith("statements x"):
            in_runs, current = True, None
            continue
        head = re.match(r"^(\S+):(\d+)-(\d+) ", line)
        if head:
            in_runs, current = False, (head.group(1), int(head.group(2)), int(head.group(3)))
            continue
        if in_runs:
            member = re.match(r"^\s+(\S+):(\d+)-(\d+) ", line)
            if member:
                runs.append((member.group(1), int(member.group(2)), int(member.group(3))))
            continue
        match = re.match(r"^\s+(exact|similar|related) ", line)
        if match and current:
            best = found.get(current)
            if best is None or LEVELS.index(match.group(1)) < LEVELS.index(best):
                found[current] = match.group(1)
    return found, runs


def flagged_lines(files, check):
    """Added lines inside a matched function (by level), and inside a repeated statement run."""
    found, runs = parse_check(check)
    dup = {level: 0 for level in LEVELS}
    for (file, start, end), level in found.items():
        dup[level] += sum(1 for n in files.get(file, []) if start <= n <= end)
    in_runs = {(f, n) for f, start, end in runs for n in files.get(f, []) if start <= n <= end}
    in_functions = {(f, n) for (f, start, end), level in found.items() if level != "related" for n in files.get(f, []) if start <= n <= end}
    return dup, len(in_runs - in_functions)


def measure(root, task, bindir):
    env = {**os.environ, "PATH": bindir + os.pathsep + os.environ["PATH"]}
    files, patch = added_lines(root)
    code = [f for f in files if f.endswith(CODE) and os.path.exists(os.path.join(root, f))]
    check = run(["lyrebird", "check", *code], cwd=root, env=env) if code else ""
    changed = run(["lyrebird", "check", "--changed"], cwd=root, env=env)
    dup, dup_runs = flagged_lines(files, check)
    added = sum(len(v) for v in files.values())
    code_added = sum(len(files[f]) for f in code)
    added_text = "\n".join(line[1:] for line in patch.splitlines() if line.startswith("+") and not line.startswith("+++"))
    lint = [f for f in code if f.endswith(".php") and "No syntax errors" not in run(["php", "-l", f], cwd=root)]
    return {
        "files": sorted(files), "added": added, "added_code": code_added,
        "dup_exact": dup["exact"], "dup_similar": dup["similar"], "dup_related": dup["related"], "dup_runs": dup_runs,
        "reused": [p for p in task["reuse"] if re.search(p, added_text)] if task["reuse"] else None,
        "lint_failures": lint, "check_output": check, "changed_output": changed, "patch": patch,
    }


def hook_message(measured):
    has_match = bool(re.search(r"^\s+(exact|similar|related) ", measured["check_output"], re.M))
    has_changed = "no unchanged copies" not in measured["changed_output"] and measured["changed_output"].strip()
    if not (has_match or has_changed):
        return None
    return ("An automatic code-similarity check ran on your change. Its output:\n\n"
            f"$ lyrebird check <your files>\n{measured['check_output']}\n"
            f"$ lyrebird check --changed\n{measured['changed_output']}\n"
            "If existing code already does the job, or a copy needs the same change, fix that now. "
            "If the matches are not real, reply 'no change needed'. Keep the reply short.")


def save(folder, name, summary, measured, extra):
    os.makedirs(folder, exist_ok=True)
    with open(os.path.join(folder, "patch.diff"), "w") as file:
        file.write(measured["patch"])
    keep = {k: v for k, v in measured.items() if k != "patch"}
    with open(os.path.join(folder, "summary.json"), "w") as file:
        json.dump({"name": name, **extra, **summary, **keep}, file, indent=1)


def spent(results):
    total = 0.0
    for name in os.listdir(results) if os.path.isdir(results) else []:
        try:
            row = json.load(open(os.path.join(results, name, "summary.json")))
        except (OSError, ValueError):
            continue
        total += row.get("extra_cost", 0) if row["arm"] == "C" else row["cost"]
    return total


def execute(task, arm, rep, bindir, project, cap):
    results = os.path.join(BASE, "results")
    ident = f"{task['id']}.{arm}.{rep}"
    folder = os.path.join(results, ident)
    if os.path.exists(os.path.join(folder, "summary.json")):
        return ident, "kept"
    if spent(results) >= cap:
        return ident, "skipped: budget"
    clone = os.path.join(BASE, "runs", ident)
    shutil.rmtree(clone, ignore_errors=True)
    os.makedirs(os.path.dirname(clone), exist_ok=True)
    run(["git", "clone", "-q", "--no-hardlinks", project, clone])
    run(["git", "config", "user.email", "run@example.invalid"], cwd=clone)
    run(["git", "config", "user.name", "run"], cwd=clone)
    env = {**os.environ, "PATH": bindir + os.pathsep + os.environ["PATH"]}
    os.makedirs(folder, exist_ok=True)
    prompt = f"{SPEC['preamble']}\n\nTask: {task['text']}"
    summary = claude(prompt, clone, env, arm, outfile=os.path.join(folder, "events.jsonl"))
    measured = measure(clone, task, bindir)
    save(folder, ident, summary, measured, {"task": task["id"], "arm": arm, "rep": rep})
    if arm == "A":
        follow = hook_message(measured)
        c_folder = os.path.join(results, f"{task['id']}.C.{rep}")
        if follow is None:
            save(c_folder, f"{task['id']}.C.{rep}", summary, measured, {"task": task["id"], "arm": "C", "rep": rep, "silent": True, "extra_cost": 0})
        else:
            os.makedirs(c_folder, exist_ok=True)
            second = claude(follow, clone, env, "A", resume=summary["session"], outfile=os.path.join(c_folder, "events.jsonl"))
            again = measure(clone, task, bindir)
            merged = {**second, "cost": summary["cost"] + second["cost"], "seconds": summary["seconds"] + second["seconds"],
                      "turns": summary["turns"] + second["turns"], "output_tokens": summary["output_tokens"] + second["output_tokens"]}
            save(c_folder, f"{task['id']}.C.{rep}", merged, again, {"task": task["id"], "arm": "C", "rep": rep, "silent": False, "extra_cost": second["cost"], "hook_message": follow})
    shutil.rmtree(clone, ignore_errors=True)
    return ident, f"${summary['cost']:.2f} {summary['seconds']:.0f}s +{measured['added']} dup {measured['dup_exact'] + measured['dup_similar']}"


def command_run(options):
    if BASE == HOME or BASE.startswith(HOME + os.sep):
        print(f"LYREBIRD_AGENT_RUNS ({BASE}) is under the home folder, so runs would load its instruction files", file=sys.stderr)
        sys.exit(2)
    tasks = [t for t in SPEC["tasks"] if not options.tasks or t["id"] in options.tasks.split(",")]
    arms = [a for a in options.arms.split(",") if a != "C"]
    if "C" in options.arms.split(",") and "A" not in arms:
        arms.append("A")
    jobs = [(t, a, r) for r in range(1, options.reps + 1) for t in tasks for a in arms]
    jobs = jobs[: options.max_runs] if options.max_runs else jobs
    bindir, project = prepare_binary(), ensure_project()
    print(f"{len(jobs)} runs, model {MODEL}, lyrebird at {run(['git', 'rev-parse', '--short', 'HEAD'], cwd=ROOT).strip()}", flush=True)
    with concurrent.futures.ThreadPoolExecutor(options.jobs) as pool:
        futures = [pool.submit(execute, t, a, r, bindir, project, options.budget_usd) for t, a, r in jobs]
        for future in concurrent.futures.as_completed(futures):
            try:
                print(*future.result(), flush=True)
            except Exception as error:
                print("failed:", repr(error), flush=True)


def spread(values):
    values = list(values)
    if not values:
        return "-"
    return f"{statistics.mean(values):.1f}±{statistics.pstdev(values):.1f}"


def load_rows(results):
    """Reads every run again from what was saved, so a better measure can be applied to old runs."""
    rows = {}
    for name in sorted(os.listdir(results)):
        folder = os.path.join(results, name)
        if not os.path.exists(os.path.join(folder, "summary.json")):
            continue
        row = json.load(open(os.path.join(folder, "summary.json")))
        row["patch"] = open(os.path.join(folder, "patch.diff")).read()
        dup, row["dup_runs"] = flagged_lines(parse_patch(row["patch"]), row["check_output"])
        row["dup_exact"], row["dup_similar"], row["dup_related"] = dup["exact"], dup["similar"], dup["related"]
        row["dup_flagged"] = row["dup_exact"] + row["dup_similar"]
        if row["arm"] != "C":
            seen = parse_events(open(os.path.join(folder, "events.jsonl")).read(), 0)
            row["lyrebird_calls"], row["edits_after_check"] = seen["lyrebird_calls"], seen["edits_after_check"]
        row.setdefault("added_code", row.get("added_php", 0))
        rows[name] = row
    for row in rows.values():
        if row["arm"] == "C":
            base = rows[f"{row['task']}.A.{row['rep']}"]
            row["lyrebird_calls"] = []
            row["changed_by_hook"] = row["patch"] != base["patch"]
    return list(rows.values())


def strongest(output):
    levels = re.findall(r"^\s+(exact|similar|related) ", output, re.M)
    return min(levels, key=LEVELS.index) if levels else ("run" if "statements x" in output else "none")


def command_report(options):
    rows = load_rows(options.results)
    arms = sorted({r["arm"] for r in rows})
    tasks = [t["id"] for t in SPEC["tasks"]]
    print("per arm, mean±sd over all runs")
    print(f"{'arm':3} {'n':>3} {'code added':>10} {'flagged':>9} {'in runs':>8} {'reused':>7} {'ran check':>10} {'cost$':>11} {'secs':>9} {'turns':>8} {'lint fails':>10}")
    for arm in arms:
        group = [r for r in rows if r["arm"] == arm]
        usable = [r for r in group if r["reused"] is not None]
        print(f"{arm:3} {len(group):>3} {spread(r['added_code'] for r in group):>10} {spread(r['dup_flagged'] for r in group):>9} "
              f"{spread(r['dup_runs'] for r in group):>8} {sum(bool(r['reused']) for r in usable):>3}/{len(usable):<3} "
              f"{sum(bool(r['lyrebird_calls']) for r in group):>5}/{len(group):<4} {statistics.mean(r['cost'] for r in group):>5.3f}±{statistics.pstdev(r['cost'] for r in group):.3f} "
              f"{spread(r['seconds'] for r in group):>9} {spread(r['turns'] for r in group):>8} {sum(bool(r['lint_failures']) for r in group):>10}")
    print("\nper task, mean over runs: code lines added / flagged as exact or similar copies / copy-of-nothing runs (reuse marker found)")
    print(f"{'task':28}" + "".join(f"{a:>22}" for a in arms))
    for task in tasks:
        cells = []
        for arm in arms:
            group = [r for r in rows if r["task"] == task and r["arm"] == arm]
            marked = [bool(r["reused"]) for r in group if r["reused"] is not None]
            reuse = f" r{sum(marked)}/{len(marked)}" if marked else ""
            cells.append(f"{statistics.mean(r['added_code'] for r in group):.0f}/{statistics.mean(r['dup_flagged'] for r in group):.0f}{reuse}")
        print(f"{task:28}" + "".join(f"{c:>22}" for c in cells))
    print("\nrepeat spread: mean within-cell sd of flagged lines")
    for arm in arms:
        sds = [statistics.pstdev([r["dup_flagged"] for r in rows if r["task"] == t and r["arm"] == arm]) for t in tasks]
        print(f"  {arm}: {statistics.mean(sds):.1f}")
    print("\narm B: what the agent saw, and whether it edited afterwards")
    for level in ("exact", "similar", "related", "run", "none"):
        group = [r for r in rows if r["arm"] == "B" and r["lyrebird_calls"] and strongest(r["lyrebird_calls"][-1]["output"]) == level]
        if group:
            acted = sum(bool(r["edits_after_check"]) for r in group)
            print(f"  strongest match {level:8} {len(group):>2} runs, edited after: {acted}")
    sizes = [c["output_chars"] for r in rows if r["arm"] == "B" for c in r["lyrebird_calls"]]
    print(f"  check output sizes (chars): median {statistics.median(sizes):.0f}, max {max(sizes)}; runs that ran check more than once: {sum(len(r['lyrebird_calls']) > 1 for r in rows if r['arm'] == 'B')}")
    print("\narm C: follow-up sent only when check had something to say")
    sent = [r for r in rows if r["arm"] == "C" and not r.get("silent")]
    print(f"  sent {len(sent)} of {len([r for r in rows if r['arm'] == 'C'])}; changed the code {sum(r['changed_by_hook'] for r in sent)}; extra cost ${sum(r.get('extra_cost', 0) for r in sent):.2f} (${statistics.mean(r['extra_cost'] for r in sent):.3f} each)")
    for level in ("exact", "similar", "related", "run"):
        group = [r for r in sent if strongest(r["hook_message"]) == level]
        if group:
            print(f"  strongest match {level:8} {len(group):>2} sent, changed code: {sum(r['changed_by_hook'] for r in group)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    runner = sub.add_parser("run")
    runner.add_argument("--tasks", default="")
    runner.add_argument("--arms", default="A,B,C")
    runner.add_argument("--reps", type=int, default=1)
    runner.add_argument("--jobs", type=int, default=3)
    runner.add_argument("--max-runs", type=int, default=0)
    runner.add_argument("--budget-usd", type=float, required=True)
    reporter = sub.add_parser("report")
    reporter.add_argument("--results", default=os.path.join(BASE, "results"))
    options = parser.parse_args()
    command_run(options) if options.command == "run" else command_report(options)


if __name__ == "__main__":
    main()

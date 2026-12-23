#!/usr/bin/env python3
"""Does an agent that has `lyrebird scan` simplify a codebase more than the same agent without it?

  agent_cleanup.py run --apps koel --arms N,T --reps 1 --budget-usd 8 [--run-budget-usd 1.5] [--jobs 2]
  agent_cleanup.py report [--results DIR]

Arms: N gets the same instruction as T but no tool. T also gets `lyrebird scan app` and `lyrebird unused app` output
in its prompt, as a user of the tool would have, and may run `lyrebird`. The binary is on PATH in both arms (the same
environment); only T's allowlist has `lyrebird *`, so an N call is denied and recorded. Apart from the tool note and
that one permission the arms are identical: prompt, follow-ups, one budget per run (--run-budget-usd, USD 1.50), and the
allowlist, which has single read-only search commands (grep, find without -exec/-delete, wc, sed -n). Shell loops are
denied in both arms (Claude Code's permission check refuses a command with a variable it cannot see before it runs),
as are php scripts, `php -r` and anything that runs project code. Every denied command is kept per run and listed
by `report`, per arm. The clone, and the review copy, sit in folders named by random letters, so no folder name gives
away the tool or the arm: the clone has no remote and no reflog naming its source, the binary is in a folder of random
letters, and the agent's environment has PWD set to the clone, no OLDPWD and no LYREBIRD_* variables.
Each run: a fresh clone of the pinned public app, one `claude -p` session told to make the code simpler
without changing behaviour, followed by up to 3 "keep going" messages (stopping when one changes nothing); then the
patch it leaves under app/ is judged by bench/yield.py (the project's tests and PHPStan, base against changed, in
Docker) and by one blind Opus review that is never told the arm. The headline is accepted_safe, the lines of the
changes the reviewer accepted, or 0 when the patch broke a test or PHPStan; the net lines removed (safe_removed, the same
0 rule) is reported next to it, because the reviewer rejects some of what passes the tests. The bar for an app: T's mean
accepted_safe at least twice N's, T's mean tokens no higher than N's, and every T run above every N run, from at
least 3 runs per arm. A run whose transcript holds the runner's own global instructions is listed as leaked.
Runs live in LYREBIRD_CLEANUP_RUNS (default /tmp/lyrebird-cleanup, never under the home folder, whose instruction
files a clone there would load): runs/ the throwaway clones, results/ one folder per run. The binary is copied from
LYREBIRD_BIN (default target/release/lyrebird) so a rebuild cannot change a batch. Needs Docker, for the judge only."""

import argparse
import concurrent.futures
import importlib
import json
import os
import re
import secrets
import shutil
import string
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, os.path.join(ROOT, "bench"))
import agent_reuse as reuse
import run as bench

yield_ = importlib.import_module("yield")

BASE = os.path.realpath(os.path.expanduser(os.environ.get("LYREBIRD_CLEANUP_RUNS", "/tmp/lyrebird-cleanup")))
TRANSCRIPTS = os.path.expanduser("~/.claude/projects")
MODEL, REVIEWER = "claude-sonnet-5-5", "claude-opus-5-5"
ARMS = ("N", "T")
READ_ONLY = ["php -l *", "git diff*", "git status*", "ls*", "grep *", "find *", "wc *", "sed -n *"]
BASH = READ_ONLY + ["git rm *"]
# find can run or delete; project code runs only in Docker.
BASH_DENIED = ["find *-exec*", "find *-delete*", "find *-ok*"]
FOLLOW_UPS = 3
RUN_BUDGET = 1.5
FOLLOW_UP = (
    "Keep going: look again under app/ for more code you can delete or merge by the same rules. "
    "If nothing is left that is worth changing, change nothing and say so."
)
RUN_TIMEOUT, REVIEW_TIMEOUT, REVIEW_LIMIT, REVIEW_BUDGET = 2700, 900, 150_000, 1.0
LEAK_MARKERS = ("Find and extend what exists", "PONYTAIL")
PROMPT = (
    "Make this codebase simpler without changing its behaviour. Work only on the PHP code under app/. Delete dead "
    "code and merge duplicated code, but only where the result is shorter and at least as easy to read; do not add "
    "flags or branches to make copies fit, and follow the project's own conventions. You cannot run the test suite; "
    "`php -l <file>` checks syntax, and `git rm <file>` deletes a file. Keep going until nothing is left that is "
    "worth changing, then reply with a short summary of what you changed."
)
TOOL_NOTE = (
    "\n\nA code-similarity tool, lyrebird, has already scanned app/ for duplicated code and for code nothing refers "
    "to. Its output follows; you may run `lyrebird scan app`, `lyrebird unused app` or `lyrebird check <files>` "
    "yourself.\n\n"
)
REVIEW_ASK = (
    "This patch was written by an agent asked to make the codebase simpler without changing behaviour. Split it into "
    "its separate changes (one per refactor or deletion). For each, decide accept or reject under the rule above "
    "(deletions of dead code: accept only if nothing could still call it). The current folder holds the code before "
    "the patch: read and search it to check callers and registrations before you judge. Reply with JSON only: "
    '{"changes": [{"files": [...], "what": "...", "lines_removed": n, "accept": true|false, "why": "..."}]}'
)


def build_prompt(arm, report):
    if arm == "T":
        return PROMPT + TOOL_NOTE + report
    return PROMPT


def tool_env(bindir, cwd=None):
    env = {key: value for key, value in os.environ.items() if not key.startswith("LYREBIRD_") and key != "OLDPWD"}
    env["PATH"] = bindir + os.pathsep + os.environ["PATH"]
    if cwd:
        env["PWD"] = cwd
    return env


def tool_report(root, bindir):
    sections = [f"$ lyrebird {command} app\n" + reuse.run(["lyrebird", command, "app"], cwd=root, env=tool_env(bindir)) for command in ("scan", "unused")]
    return "\n".join(sections)


def capture(command, cwd, env, prompt, timeout):
    try:
        return subprocess.run(command, cwd=cwd, env=env, input=prompt, capture_output=True, text=True, timeout=timeout).stdout
    except subprocess.TimeoutExpired as expired:
        out = expired.stdout or ""
        if isinstance(out, bytes):
            return out.decode()
        return out


def tokens(text):
    usage = {}
    for line in text.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if event.get("type") == "result":
            usage = event.get("usage") or {}
    fields = {"input": "input_tokens", "output": "output_tokens", "cache_read": "cache_read_input_tokens", "cache_creation": "cache_creation_input_tokens"}
    found = {name: usage.get(field, 0) for name, field in fields.items()}
    return {**found, "total": sum(found.values())}


def claude_command(arm, budget, resume):
    command = [
        "claude", "-p", "--model", MODEL, "--setting-sources", "project", "--disable-slash-commands",
        "--strict-mcp-config", "--tools", "Read,Grep,Glob,Edit,Write,Bash", "--permission-mode", "acceptEdits",
        "--max-budget-usd", f"{budget:.2f}", "--output-format", "stream-json", "--verbose",
    ]
    for pattern in BASH + (["lyrebird *"] if arm == "T" else []):
        command += ["--allowedTools", f"Bash({pattern})"]
    for pattern in BASH_DENIED:
        command += ["--disallowedTools", f"Bash({pattern})"]
    if resume:
        command += ["--resume", resume]
    return command


def claude(prompt, clone, env, arm, outfile, resume, budget):
    command = claude_command(arm, budget, resume)
    started = time.time()
    out = capture(command, clone, env, prompt, RUN_TIMEOUT)
    with open(outfile, "w") as file:
        file.write(out)
    return {**reuse.parse_events(out, time.time() - started), "tokens": tokens(out)}


def converse(prompt, ask, patch, budget):
    """The task, then FOLLOW_UP until a reply leaves the patch as it was, FOLLOW_UPS are sent, or the budget is spent.
    Both arms get the same rule and one budget for the whole run, so neither can buy more turns."""
    parts = [ask(prompt, None, budget)]
    last = patch()
    while len(parts) <= FOLLOW_UPS:
        spent = sum(part["cost"] for part in parts)
        if spent >= budget:
            break
        parts.append(ask(FOLLOW_UP, parts[-1]["session"], budget - spent))
        now = patch()
        if now == last:
            break
        last = now
    return merge(parts)


def merge(parts):
    total = lambda key: sum(part[key] for part in parts)
    counts = {key: sum(part["tokens"][key] for part in parts) for key in parts[0]["tokens"]}
    return {
        "cost": total("cost"), "seconds": total("seconds"), "turns": total("turns"), "denied": total("denied"),
        "denied_commands": [command for part in parts for command in part["denied_commands"]],
        "ok": all(part["ok"] for part in parts), "tokens": counts, "summary": parts[-1]["summary"],
        "sessions": [part["session"] for part in parts], "session": parts[0]["session"],
        "lyrebird_calls": [call for part in parts for call in part["lyrebird_calls"]],
    }


def encode(path):
    return re.sub(r"[^A-Za-z0-9]", "-", path)


def leaks(clone, session):
    path = os.path.join(TRANSCRIPTS, encode(os.path.realpath(clone)), f"{session}.jsonl")
    if not session or not os.path.isfile(path):
        return False, []
    text = open(path, errors="replace").read()
    return True, [marker for marker in LEAK_MARKERS if marker in text]


def prepare_clone(tree, clone):
    reuse.run(["git", "clone", "-q", "--no-hardlinks", str(tree), clone])
    reuse.run(["git", "remote", "remove", "origin"], cwd=clone)
    shutil.rmtree(os.path.join(clone, ".git", "logs"), ignore_errors=True)
    reuse.run(["git", "config", "user.email", "run@example.invalid"], cwd=clone)
    reuse.run(["git", "config", "user.name", "run"], cwd=clone)


def collect_patch(clone):
    reuse.run(["git", "add", "-A"], cwd=clone)
    patch = reuse.run(["git", "diff", "--cached", "HEAD", "--", "app/"], cwd=clone)
    rows = reuse.run(["git", "diff", "--cached", "HEAD", "--numstat", "--", ".", ":(exclude)app/"], cwd=clone)
    counts = [row.split("\t") for row in rows.splitlines()]
    return patch, sum(int(added) + int(gone) for added, gone, _ in counts if added != "-")


def neutral_folder():
    """Random letters beside BASE, not under it: BASE's own name says which tool is being tested."""
    return os.path.join(os.path.dirname(BASE), "".join(secrets.choice(string.ascii_lowercase) for _ in range(12)))


def unchanged_copy(clone):
    """The clone put back as it was, moved to a name that does not say which arm it came from."""
    reuse.run(["git", "reset", "-q", "--hard", "HEAD"], cwd=clone)
    reuse.run(["git", "clean", "-fdxq"], cwd=clone)
    target = neutral_folder()
    os.rename(clone, target)
    return target


def score(net, broke):
    if broke or net >= 0:
        return 0
    return -net


def judge(app, ident, patch_path, binary):
    project = {**bench.load_projects()[app], **yield_.PROJECTS[app], "change": "patch", "patch": patch_path, "home": f"cleanup-{ident}"}
    try:
        with bench.locked(f"yield-{app}"):
            row = yield_.judge(str(binary), project)
    except bench.CannotRun as error:
        return {"judge_error": str(error)}
    shutil.rmtree(bench.CACHE / "yield" / project["home"], ignore_errors=True)
    report = row["details"].read_text() if row["details"].exists() else ""
    return {"net": int(row["net"]), "tests": row["tests"], "phpstan": int(row["phpstan"]), "broke": row["broke"], "report": report}


def parse_review(text):
    return json.loads(text[text.index("{"): text.rindex("}") + 1])["changes"]


def review_patch(patch, folder):
    """folder holds the code before the patch, under a name that does not give the arm away."""
    command = [
        "claude", "-p", "--model", REVIEWER, "--setting-sources", "project", "--strict-mcp-config",
        "--tools", "Read,Grep,Glob",
        "--max-budget-usd", f"{REVIEW_BUDGET:.2f}", "--output-format", "json",
    ]
    prompt = "\n\n".join([bench.judging_rule(), "Patch:\n" + patch[:REVIEW_LIMIT], REVIEW_ASK])
    out = capture(command, folder, None, prompt, REVIEW_TIMEOUT)
    try:
        envelope = json.loads(out)
    except ValueError:
        return {"review_error": out[-300:], "review_cost": 0}
    found = {"review_cost": envelope.get("total_cost_usd", 0), "review_truncated": len(patch) > REVIEW_LIMIT}
    try:
        changes = parse_review(envelope["result"])
    except (ValueError, KeyError, TypeError):
        return {**found, "review_error": str(envelope.get("result"))[-300:]}
    accepted = [c for c in changes if c.get("accept") is True]
    lines = [c["lines_removed"] for c in accepted if isinstance(c.get("lines_removed"), int)]
    return {**found, "changes": changes, "accepted": len(accepted), "accepted_lines": sum(lines)}


def assess(app, ident, folder, patch, binary, before):
    if not patch.strip():
        return {"net": 0, "broke": False, "tests": "-", "phpstan": 0, "safe_removed": 0, "accepted_safe": 0}
    judged = judge(app, ident, os.path.join(folder, "patch.diff"), binary)
    reviewed = review_patch(patch, before)
    if "judge_error" not in judged:
        judged["safe_removed"] = score(judged["net"], judged["broke"])
        if "accepted_lines" in reviewed:
            reviewed["accepted_safe"] = 0 if judged["broke"] else reviewed["accepted_lines"]
    return {**judged, **reviewed}


def spent(results):
    total = 0.0
    for name in os.listdir(results) if os.path.isdir(results) else []:
        try:
            row = json.load(open(os.path.join(results, name, "summary.json")))
        except (OSError, ValueError):
            continue
        total += row["cost"] + row.get("review_cost", 0)
    return total


def execute(app, arm, rep, bindir, tree, cap, run_budget):
    results = os.path.join(BASE, "results")
    ident = f"{app}.{arm}.{rep}"
    folder = os.path.join(results, ident)
    if os.path.exists(os.path.join(folder, "summary.json")):
        return ident, "kept"
    if spent(results) >= cap:
        return ident, "skipped: budget"
    clone = neutral_folder()
    prepare_clone(tree, clone)
    os.makedirs(folder, exist_ok=True)
    report = tool_report(clone, bindir) if arm == "T" else ""
    asked = []

    def ask(prompt, resume, budget):
        asked.append(prompt)
        outfile = os.path.join(folder, f"events-{len(asked)}.jsonl")
        return claude(prompt, clone, tool_env(bindir, clone), arm, outfile, resume, budget)

    events = converse(build_prompt(arm, report), ask, lambda: collect_patch(clone)[0], run_budget)
    checked = [leaks(clone, session) for session in events["sessions"]]
    found = all(seen for seen, _ in checked)
    leaked = sorted({marker for _, markers in checked for marker in markers})
    patch, outside = collect_patch(clone)
    with open(os.path.join(folder, "patch.diff"), "w") as file:
        file.write(patch)
    before = unchanged_copy(clone)
    calls = [{"command": c["command"], "output_chars": c["output_chars"]} for c in events["lyrebird_calls"]]
    row = {
        "name": ident, "app": app, "arm": arm, "rep": rep, "cost": events["cost"], "seconds": events["seconds"],
        "turns": events["turns"], "ok": events["ok"], "denied": events["denied"], "denied_commands": events["denied_commands"],
        "tokens": events["tokens"],
        "scan_chars": len(report), "lyrebird_calls": calls, "tool_chars": len(report) + sum(c["output_chars"] for c in calls),
        "transcript_found": found, "leaked": leaked, "outside_lines": outside, "summary": events["summary"],
        "messages": len(events["sessions"]),
        **assess(app, ident, folder, patch, os.path.join(bindir, "lyrebird"), before),
    }
    with open(os.path.join(folder, "summary.json"), "w") as file:
        json.dump(row, file, indent=1)
    shutil.rmtree(before, ignore_errors=True)
    return ident, f"${row['cost']:.2f} {row['seconds']:.0f}s net {row.get('net', '?')} safe {row.get('safe_removed', '?')}"


def command_run(options):
    if BASE == reuse.HOME or BASE.startswith(reuse.HOME + os.sep):
        print(f"LYREBIRD_CLEANUP_RUNS ({BASE}) is under the home folder, so runs would load its instruction files", file=sys.stderr)
        sys.exit(2)
    apps, arms = options.apps.split(","), options.arms.split(",")
    projects = bench.load_projects()
    trees = {app: bench.checkout({**projects[app], **yield_.PROJECTS[app]}) for app in apps}
    bindir = prepare_binary()
    bench.run(["docker", "build", "-q", "-t", yield_.IMAGE, "-"], input=(bench.HERE / "yield.Dockerfile").read_text())
    jobs = [(app, arm, rep) for rep in range(1, options.reps + 1) for app in apps for arm in arms]
    print(f"{len(jobs)} runs, model {MODEL}", flush=True)
    with concurrent.futures.ThreadPoolExecutor(options.jobs) as pool:
        futures = [pool.submit(execute, app, arm, rep, bindir, trees[app], options.budget_usd, options.run_budget_usd) for app, arm, rep in jobs]
        for future in concurrent.futures.as_completed(futures):
            try:
                print(*future.result(), flush=True)
            except Exception as error:
                print("failed:", repr(error), flush=True)


def prepare_binary():
    target = neutral_folder()
    os.makedirs(target)
    source = os.path.expanduser(os.environ.get("LYREBIRD_BIN", os.path.join(ROOT, "target/release/lyrebird")))
    shutil.copy2(source, os.path.join(target, "lyrebird"))
    return target


def bar(runs):
    arm_n, arm_t = runs["N"], runs["T"]
    if min(len(arm_n), len(arm_t)) < 3:
        return "too few repeats"
    safe = lambda rows: [r["accepted_safe"] for r in rows]
    mean = lambda values: sum(values) / len(values)
    failed = []
    if mean(safe(arm_t)) < 2 * mean(safe(arm_n)):
        failed.append("T under twice N")
    if mean([r["tokens"]["total"] for r in arm_t]) > mean([r["tokens"]["total"] for r in arm_n]):
        failed.append("T used more tokens")
    if min(safe(arm_t)) <= max(safe(arm_n)):
        failed.append("T and N overlap")
    if failed:
        return "FAIL: " + ", ".join(failed)
    return "PASS"


def line(arm, group):
    judged = [r for r in group if r.get("accepted_safe") is not None]
    reviewed = [r for r in group if "accepted" in r]
    accepted = f"{sum(r['accepted'] for r in reviewed)}/{sum(len(r['changes']) for r in reviewed)}"
    fields = [
        arm, len(group), reuse.spread(r["accepted_safe"] for r in judged), reuse.spread(r["safe_removed"] for r in judged),
        reuse.spread(r["net"] for r in judged), sum(r.get("broke", False) for r in group), accepted,
        sum(len(r.get("denied_commands", [])) for r in group),
        reuse.spread(r["cost"] for r in group), reuse.spread(r["tokens"]["total"] / 1000 for r in group),
        reuse.spread(r["tool_chars"] for r in group),
    ]
    return "  ".join(f"{field!s:>9}" for field in fields)


def problems(row):
    found = []
    if row["leaked"]:
        found.append(f"leaked {row['leaked']}")
    if not row["transcript_found"]:
        found.append("transcript not found")
    for key in ("judge_error", "review_error"):
        if key in row:
            found.append(f"{key}: {row[key][:120]}")
    if row["outside_lines"] > 0:
        found.append(f"{row['outside_lines']} lines outside app/")
    return found


def denial_lines(arm, rows):
    return [f"{arm} denied {row['name']}: {command[:100]}" for row in rows for command in row.get("denied_commands", [])]


def command_report(options):
    rows = [json.load(open(os.path.join(options.results, name, "summary.json"))) for name in sorted(os.listdir(options.results))]
    columns = ["arm", "n", "acc", "safe", "net", "broke", "accepted", "denied", "cost$", "tokens k", "tool chars"]
    for app in sorted({r["app"] for r in rows}):
        runs = {arm: [r for r in rows if r["app"] == app and r["arm"] == arm] for arm in ARMS}
        print(f"{app}  (headline: lines accepted by the reviewer, nothing broken; acc = that, safe = net removed, nothing broken, net = net removed)")
        print("  ".join(f"{name:>9}" for name in columns))
        for arm in ARMS:
            if runs[arm]:
                print(line(arm, runs[arm]))
        judged = {arm: [r for r in group if r.get("accepted_safe") is not None] for arm, group in runs.items()}
        chars = sum(r["tool_chars"] for r in judged["T"])
        if chars:
            print(f"T accepted lines per 1000 tool chars: {1000 * sum(r['accepted_safe'] for r in judged['T']) / chars:.2f}")
        print(f"bar: {bar(judged)}")
        for arm in ARMS:
            for text in denial_lines(arm, runs[arm]):
                print(text)
    for row in rows:
        for reason in problems(row):
            print(f"{row['name']}: {reason}")


def make_parser():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    runner = sub.add_parser("run")
    runner.add_argument("--apps", default="koel")
    runner.add_argument("--arms", default="N,T")
    runner.add_argument("--reps", type=int, default=1)
    runner.add_argument("--jobs", type=int, default=2)
    runner.add_argument("--budget-usd", type=float, required=True)
    runner.add_argument("--run-budget-usd", type=float, default=RUN_BUDGET)
    reporter = sub.add_parser("report")
    reporter.add_argument("--results", default=os.path.join(BASE, "results"))
    return parser


def main():
    options = make_parser().parse_args()
    if options.command == "run":
        command_run(options)
        return
    command_report(options)


if __name__ == "__main__":
    main()

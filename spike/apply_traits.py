"""Makes every trait move that `lyrebird scan` suggests, so that an app's own checks can judge the advice.
It decides nothing about safety itself. Run it on a throwaway copy with a clean Git tree.
Traits go in a Concerns folder beside the first copy: frameworks load every file in some folders as
something else (Laravel Pennant treats each file in app/Features as a feature).
Usage: apply_traits.py <binary> <app dir> [--trace[=<log>]] [--git-dir=<dir> --work-tree=<dir>]
--trace makes every moved method log its name to .git/lyrebird-reached when it runs, to count how many
of them the app's tests reach. --trace=<log> names that file as the running code sees it.
--git-dir and --work-tree are for a copy whose Git data is kept outside it."""

import json
import pathlib
import re
import subprocess
import sys
from collections import defaultdict

binary, root = sys.argv[1], pathlib.Path(sys.argv[2])
options = dict(option.partition("=")[::2] for option in sys.argv[3:])
git_dir = pathlib.Path(options.get("--git-dir", root / ".git"))
work_tree = options.get("--work-tree", str(root))
tracing = "--trace" in options
reached = options.get("--trace") or (git_dir / "lyrebird-reached").resolve()
CLASS = re.compile(r"^\s*(?:(?:abstract|final|readonly)\s+)*(?:class|trait|enum)\s+\w+")
command = [binary, "scan", str(root), "--json", "--all"]
report = json.loads(subprocess.run(command, capture_output=True, text=True, check=True).stdout)
groups = [group for group in report["groups"] if "trait_classes" in group]

files = {}


def lines_of(path):
    if path not in files:
        files[path] = (root / path).read_text(errors="surrogateescape").split("\n")
    return files[path]


def declared_at(path, line):
    return next(at for at in range(line - 1, -1, -1) if CLASS.match(lines_of(path)[at]))


def namespace(path):
    found = re.search(r"^namespace ([\w\\]+);", "\n".join(lines_of(path)), re.M)
    return found[1] if found else ""


removed, used, created, taken = defaultdict(set), defaultdict(set), {}, set()
methods = skipped = 0
for group in groups:
    # A second group over the same lines would move a method that has already gone.
    if any(removed[member["path"]] & set(range(member["start"] - 1, member["end"])) for member in group["members"]):
        skipped += 1
        continue
    first = group["members"][0]
    beside, source = pathlib.Path(first["path"]).parent, lines_of(first["path"])
    home = str(beside / "Concerns")
    trait_space = "\\".join(part for part in (namespace(first["path"]), "Concerns") if part)
    name = "Shares" + first["name"][0].upper() + first["name"][1:]
    number = 2
    while (root / home / f"{name}.php").exists() or name in taken:
        name = "Shares" + first["name"][0].upper() + first["name"][1:] + str(number)
        number += 1
    taken.add(name)
    bodies = {}
    for member in group["members"]:
        path, start, end = member["path"], member["start"] - 1, member["end"]
        holder = (path, declared_at(path, member["start"]))
        used[holder].add((trait_space, name))
        if member["name"] not in bodies and path == first["path"]:
            body = lines_of(path)[start:end]
            if tracing:
                brace = next(at for at, line in enumerate(body) if "{" in line)
                log = f"\\error_log('{name}::{member['name']}'.PHP_EOL, 3, '{reached}');"
                body[brace] = body[brace].replace("{", "{ " + log, 1)
            bodies[member["name"]] = "\n".join(body)
        while start and lines_of(path)[start - 1].strip().startswith(("*", "/**", "//")):
            start -= 1
        if end < len(lines_of(path)) and not lines_of(path)[end].strip():
            end += 1
        removed[path].update(range(start, end))
    methods += len(bodies)
    text = "\n\n".join(bodies.values())
    imports = [
        line
        for line in source
        if (found := re.match(r"use (?:[\w\\]*\\)?(\w+)(?: as (\w+))?;", line))
        and re.search(rf"\b{found[2] or found[1]}\b", text)
    ]
    # Neighbours named without an import are no longer neighbours from inside Concerns.
    for word in sorted(set(re.findall(r"(?<![\\$\w>:])[A-Z]\w+", text))):
        if (root / beside / f"{word}.php").exists() and not any(re.search(rf"\b{word};", line) for line in imports):
            imports.append(f"use {namespace(first['path'])}\\{word};")
    strict = ["declare(strict_types=1);", ""] if any("declare(strict_types=1)" in line for line in source) else []
    spaced = [f"namespace {trait_space};", ""]
    imports = imports + [""] if imports else []
    created[f"{home}/{name}.php"] = "\n".join(
        ["<?php", "", *strict, *spaced, *imports, f"trait {name}", "{", text, "}", ""]
    )

for path, source in files.items():
    added = defaultdict(list)
    imports = set()
    for (file, declaration), traits in used.items():
        if file != path:
            continue
        brace = next(at for at in range(declaration, len(source)) if "{" in source[at])
        for home, name in sorted(traits):
            added[brace].append(f"    use {name};")
            if home != namespace(path):
                imports.add(f"use {home}\\{name};")
    # An import joins the file's import block; a file without one gets a block after its namespace.
    block = next((at for at, line in enumerate(source) if line.startswith("use ")), None)
    out = []
    for at, line in enumerate(source):
        if imports and at == block:
            out.extend(sorted(imports))
        if at not in removed[path]:
            out.append(line)
        out.extend(added[at])
        if imports and block is None and line.startswith("namespace "):
            out.extend(["", *sorted(imports)])
    (root / path).write_text("\n".join(out), errors="surrogateescape")
for path, contents in created.items():
    (root / path).parent.mkdir(exist_ok=True)
    (root / path).write_text(contents, errors="surrogateescape")

command = ["git", f"--git-dir={git_dir}", f"--work-tree={work_tree}", "diff", "--no-ext-diff", "--numstat"]
changed = subprocess.run(command, capture_output=True, text=True, check=True)
net = sum(int(row.split()[1]) - int(row.split()[0]) for row in changed.stdout.splitlines())
net -= sum(contents.count("\n") for contents in created.values())
(git_dir / "lyrebird-traits").write_text("\n".join(created))
print(
    f"{len(groups) - skipped} traits, {methods} methods, {skipped} skipped, predicted "
    f"{sum(group['removable'] for group in groups)} lines removed, actually removed {net}"
)

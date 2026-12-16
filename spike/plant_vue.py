"""Copies real template blocks from a codebase and edits each copy in known ways.
Usage: plant_vue.py <dir> <out>, then recall.sh <out> lyrebird scan --all"""

import os
import random
import re
import sys

root, out = sys.argv[1:]
random.seed(7)
OPEN = re.compile(r"^(\s*)<([A-Za-z][\w.-]*)(?=[\s>/]|$)")
SMALLEST = int(os.environ.get("SMALLEST", 12))
VALUE = re.compile(r'([:@#\w.-]+)="([^"]*)"')


def indent(line):
    return len(line) - len(line.lstrip())


def element_end(lines, start):
    """Last line of the element opening on this line, going by indentation."""
    pad, name = OPEN.match(lines[start]).groups()
    if re.search(rf"</{re.escape(name)}>\s*$|/>\s*$", lines[start]):
        return start
    for i in range(start + 1, len(lines)):
        if indent(lines[i]) == len(pad) and lines[i].strip():
            if re.match(rf"</{re.escape(name)}>", lines[i].strip()) or lines[i].strip() == "/>":
                return i
            if lines[i].strip() not in (">",):
                return None
    return None


def elements(block, most):
    """Elements inside the block, up to this many lines."""
    found = []
    for i in range(1, len(block) - 1):
        if OPEN.match(block[i]):
            end = element_end(block, i)
            if end is not None and end - i < most:
                found.append((i, end))
    return found


def parts(block):
    """Tags plus attributes: a rough size that ignores how the markup is wrapped."""
    text = "\n".join(block)
    return len(re.findall(r"<[A-Za-z]", text)) + len(VALUE.findall(text))


def blocks():
    found = []
    for folder, _, names in sorted(os.walk(root)):
        if "node_modules" in folder or "/tests" in folder:
            continue
        for name in sorted(n for n in names if n.endswith(".vue")):
            lines = open(os.path.join(folder, name), errors="replace").read().split("\n")
            starts = [i for i, line in enumerate(lines) if re.match(r"<template[ >]", line)]
            if not starts or "</template>" not in lines:
                continue
            last = len(lines) - lines[::-1].index("</template>") - 1
            body = [line.expandtabs(4) for line in lines[starts[0] + 1 : last]]
            options = []
            for i, line in enumerate(body):
                end = element_end(body, i) if OPEN.match(line) else None
                if end and 7 <= end - i + 1 <= 80:
                    block = [line[indent(body[i]) :] for line in body[i : end + 1]]
                    if parts(block) >= SMALLEST and len(elements(block, 99)) >= 2:
                        options.append(block)
            if options:
                found.append(random.choice(options))
    random.shuffle(found)
    return found[:300]


def values(block):
    text = "\n".join(block)
    text = VALUE.sub(
        lambda m: m[0] if m[1] == "class" else f'{m[1]}="' + re.sub(r"\b([a-z]\w+)", r"\1Alt", m[2]) + '"', text
    )
    text = re.sub(r"(>\s*)([^<>{}]*\w[^<>{}]*)(\s*<)", r"\1Other words here\3", text)
    return re.sub(r"{{\s*([a-z]\w*)", r"{{ \1Alt", text).split("\n")


def classes(block):
    return re.sub(r'(?<!:)\bclass="([^"\s]+)', r'class="mt-7 \1-x', "\n".join(block)).split("\n")


def attribute_added(block):
    i = random.choice([i for i, line in enumerate(block) if OPEN.match(line)])
    return block[:i] + [OPEN.sub(r'\1<\2 data-added="yes"', block[i])] + block[i + 1 :]


def attribute_removed(block):
    lines = [i for i, line in enumerate(block) if re.search(r'\s[:@\w.-]+="[^"]*"', line)]
    if not lines:
        return None
    i = random.choice(lines)
    return block[:i] + [re.sub(r'\s[:@\w.-]+="[^"]*"', "", block[i], count=1)] + block[i + 1 :]


def element_added(block):
    i = random.choice(elements(block, 99))[0]
    pad = " " * indent(block[i])
    return block[:i] + [f'{pad}<p class="note" :title="hint">Added here</p>'] + block[i:]


def element_removed(block):
    small = elements(block, max(1, len(block) // 4))
    if not small:
        return None
    start, end = random.choice(small)
    return block[:start] + block[end + 1 :]


def wrapped(block):
    start, end = random.choice(elements(block, 99))
    pad = " " * indent(block[start])
    inner = ["    " + line for line in block[start : end + 1]]
    return block[:start] + [f'{pad}<div class="wrapper">', *inner, f"{pad}</div>"] + block[end + 1 :]


def swapped(block):
    found = elements(block, 99)
    pairs = [(a, b) for a in found for b in found if b[0] == a[1] + 1 and indent(block[a[0]]) == indent(block[b[0]])]
    if not pairs:
        return None
    (a, b), (c, d) = random.choice(pairs)
    return block[:a] + block[c : d + 1] + block[a : b + 1] + block[d + 1 :]


def bigger(block):
    rows = [f'    <my-row :rank="{n}" label="Row {n}" @open="show({n})"><b>{n}</b></my-row>' for n in range(8)]
    return ["<section>", *rows[:4], *("    " + line for line in block), *rows[4:], "</section>"]


def several(block):
    for edit in (values, classes, attribute_added, element_removed):
        block = edit(block) or block
    return block


EDITS = {
    "text_and_values_changed": values,
    "class_lists_changed": classes,
    "one_attribute_added": attribute_added,
    "one_attribute_removed": attribute_removed,
    "one_element_added": element_added,
    "one_element_removed": element_removed,
    "one_element_wrapped": wrapped,
    "two_siblings_swapped": swapped,
    "pasted_into_bigger_template": bigger,
    "several_at_once": several,
}


def write(folder, name, block):
    with open(os.path.join(folder, name), "w") as file:
        file.write("\n".join(["<template>", *("    " + line for line in block), "</template>", ""]))


planted = blocks()
for name, edit in EDITS.items():
    folder = os.path.join(out, name)
    os.makedirs(folder, exist_ok=True)
    for i, block in enumerate(planted):
        copy = edit(block)
        write(folder, f"o_{i}.vue", block)
        if copy and copy != block:
            write(folder, f"m_{i}.vue", copy)
print(root, len(planted))

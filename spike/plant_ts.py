"""Copies real TypeScript functions from .ts files and <script lang="ts"> blocks and edits each copy in known ways.
Usage: plant_ts.py <dir> <out>, then recall.sh <out> lyrebird scan --all

Functions are cut out by indentation, so the code must be formatted (Prettier or alike)."""

import os
import random
import re
import sys

SAMPLE = 300
LONGEST = 100
NOT_METHODS = r"(?!(?:if|for|while|switch|catch|return|await|new|else|do|function|typeof)\b)"
# (how a function's first line looks, how the line that opens its body must end)
STARTS = (
    (re.compile(r"(export )?(default )?(async )?function\b\*?\s*\w"), re.compile(r"\{$")),
    (re.compile(r"(export )?const \w+(: [^=]+)? = (async )?(<[^>]*>)?(\(|\w+ =>)"), re.compile(r"=> \{$")),
    (
        re.compile(r"((public|private|protected|static|override|async|get|set) )*" + NOT_METHODS + r"\w+(<[^()]*>)?\("),
        re.compile(r"(?<!=>)(?<!function )\)(\s*:[^=()]+)? \{$"),
    ),
)
QUOTED = r"'(?:\\.|[^'\\\n])*'|\"(?:\\.|[^\"\\\n])*\"|`(?:\\.|[^`\\])*`"
HIDDEN = re.compile(
    rf"//[^\n]*|/\*.*?\*/|{QUOTED}|(?<=[=(,:?!&|;{{}}\[])(\s*)/(?![/*])(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/\\\n\[])+/", re.S
)
CONTINUES = ("}", ")", "]", ".", "?", ":", "&&", "||", "else", "|", "&", "+", "-", "*", "=")


def indent(line):
    return len(line) - len(line.lstrip())


def balanced(block):
    """Brackets pair up once strings, comments and regular expressions are out of the way."""
    bare = HIDDEN.sub("", "\n".join(block))
    return all(bare.count(a) == bare.count(b) for a, b in ("{}", "()", "[]"))


def script_of(vue):
    return "\n".join(re.findall(r"^<script\b[^>]*\blang=\"ts\"[^>]*>\n(.*?)^</script>", vue, re.S | re.M))


def header_end(lines, at, pad, opens):
    """The line that opens the body, when the signature starting at `at` has one."""
    for i in range(at, len(lines)):
        line = lines[i]
        closes_signature = i > at and indent(line) == pad and line.lstrip().startswith(")")
        if i == at or closes_signature:
            if opens.search(line.rstrip()):
                return i
            if line.rstrip().endswith((";", "}")):
                return None
            continue
        if line.strip() and indent(line) <= pad:
            return None
    return None


def body_end(lines, header, pad):
    for i in range(header + 1, len(lines)):
        line = lines[i]
        if not line.strip():
            continue
        if indent(line) < pad:
            return None
        if indent(line) == pad:
            if line.strip() in ("}", "};", "},"):
                return i
            return None
    return None


def split_statements(body):
    pad = min((indent(line) for line in body if line.strip()), default=0)
    found = []
    for line in body:
        if found and (indent(line) > pad or line.lstrip().startswith(CONTINUES)):
            found[-1].append(line)
        else:
            found.append([line])
    return found


def functions(source):
    lines = [line for line in source.expandtabs(4).split("\n") if line.strip() and not line.lstrip().startswith("//")]
    found = []
    for at, line in enumerate(lines):
        pad = indent(line)
        for starts, opens in STARTS:
            if not starts.match(line.lstrip()):
                continue
            header = header_end(lines, at, pad, opens)
            if header is None:
                continue
            end = body_end(lines, header, pad)
            if end is None:
                continue
            block = [inner[pad:] for inner in lines[at : end + 1]]
            block[-1] = block[-1].rstrip(",")
            if len(block) <= LONGEST and len(split_statements(lines[header + 1 : end])) >= 3 and balanced(block):
                found.append(block)
            break
    return found


def parts(block):
    """Signature, statements, closing line."""
    header = next(i for i, line in enumerate(block) if line.endswith("{") and indent(line) == 0)
    return block[: header + 1], split_statements(block[header + 1 : -1]), block[-1:]


def joined(head, statements, tail):
    return [*head, *(line for statement in statements for line in statement), *tail]


def declared(block):
    head = "\n".join(parts(block)[0])
    text = "\n".join(block)
    names = set(re.findall(r"\b(?:const|let|var)\s+([A-Za-z_]\w*)", text))
    for inner in re.findall(r"\b(?:const|let)\s*[{\[]([^}\]=]*)[}\]]", text):
        names.update(re.findall(r"[A-Za-z_]\w*", inner))
    if "(" in head:
        names.update(re.findall(r"[(,]\s*([a-z_]\w*)\??\s*(?=[:,)=])", head))
    return names


def renamed(block, host):
    names = declared(block)
    text = "\n".join(block)
    if names:
        text = re.sub(rf"(?<![.\w$])({'|'.join(sorted(names, key=len, reverse=True))})(?![\w$])", r"\1Other", text)
    text = re.sub(r"(['\"])((?:\\.|(?!\1)[^\\\n])*)\1", r"\1\2other\1", text)
    return re.sub(r"(?<![\w.$])\d+(?![\w.])", lambda number: str(int(number[0]) + 7), text).split("\n")


def substituted(pattern):
    def edit(block, host):
        return re.sub(pattern, r"\g<0>Other", "\n".join(block)).split("\n")

    return edit


def inserted(block, count):
    head, statements, tail = parts(block)
    pad = " " * indent(statements[0][0])
    for i in range(count, 0, -1):
        statements.insert(len(statements) * i // (count + 1), [f"{pad}console.log('step {i}');"])
    return joined(head, statements, tail)


def removed(block, host):
    head, statements, tail = parts(block)
    del statements[len(statements) // 2]
    return joined(head, statements, tail)


def swapped(block, host):
    head, statements, tail = parts(block)
    statements[0], statements[1] = statements[1], statements[0]
    return joined(head, statements, tail)


def pasted(block, host):
    head, statements, tail = parts(host)
    return joined(head, statements + parts(block)[1], tail)


method_names = substituted(r"(?<!\.)\.[A-Za-z_]\w*(?=\()")
property_names = substituted(r"(?<!\.)\.[A-Za-z_]\w*(?![\w(<])")
type_names = substituted(r"(?<![.\w'\"`])[A-Z][a-z]\w*")


def drift_light(block, host):
    return inserted(renamed(block, host), 1)


def drift_medium(block, host):
    return removed(method_names(drift_light(block, host), host), host)


def drift_heavy(block, host):
    return swapped(property_names(type_names(inserted(drift_medium(block, host), 1), host), host), host)


EDITS = {
    "renamed_variables_and_literals": renamed,
    "one_line_added": lambda block, host: inserted(block, 1),
    "three_lines_added": lambda block, host: inserted(block, 3),
    "one_statement_removed": removed,
    "two_statements_swapped": swapped,
    "property_names_changed": property_names,
    "method_names_changed": method_names,
    "type_names_changed": type_names,
    "pasted_into_bigger_function": pasted,
    "drift_light": drift_light,
    "drift_medium": drift_medium,
    "drift_heavy": drift_heavy,
}


def collect(root):
    found = []
    for folder, folders, names in os.walk(root):
        folders[:] = sorted(f for f in folders if f not in ("node_modules", "vendor", "tests", "__tests__", "dist"))
        for name in sorted(names):
            vue = name.endswith(".vue")
            script = name.endswith(".ts") and not name.endswith((".d.ts", ".test.ts", ".spec.ts", ".min.ts"))
            if not vue and not script:
                continue
            with open(os.path.join(folder, name), errors="replace") as file:
                source = file.read()
            if vue:
                source = script_of(source)
            found += functions(source)
    return found


def wrapped(block, name):
    """A method on its own does not parse, so it goes back into a class."""
    if re.match(r"(export )?(default )?(async )?(function|const)\b", block[0]):
        return "\n".join(block) + "\n"
    return "\n".join([f"class {name} {{", *("    " + line for line in block), "}", ""])


def main(root, out):
    random.seed(1)
    planted = collect(root)
    random.shuffle(planted)
    planted = planted[:SAMPLE]
    for name, edit in EDITS.items():
        folder = os.path.join(out, name)
        os.makedirs(folder, exist_ok=True)
        for i, block in enumerate(planted):
            copy = edit(list(block), planted[(i + 7) % len(planted)])
            if copy == block or not balanced(copy):
                continue
            for prefix, node in (("o", block), ("m", copy)):
                with open(os.path.join(folder, f"{prefix}_{i}.ts"), "w") as file:
                    file.write(wrapped(node, f"C{prefix}{i}"))
    print(root, len(planted))


if __name__ == "__main__":
    main(*sys.argv[1:])

"""Deletes every method `lyrebird unused` lists, with its comments and attributes, so that an app's own checks can
judge the advice. Classes, plain functions and anything marked as callable from outside stay.
Run it on a throwaway copy."""

from collections import defaultdict

COMMENT = ("//", "/*", "*", "#")


def first_line(lines, start):
    """Where the method's comments and attributes begin."""
    while start:
        above = lines[start - 1].strip()
        if above.startswith(COMMENT):
            start -= 1
            continue
        if not above.endswith("]"):
            return start
        # The last line of an attribute that runs over several.
        opening = start - 1
        while opening and lines[opening].strip() and not lines[opening].strip().startswith("#["):
            opening -= 1
        if not lines[opening].strip().startswith("#["):
            return start
        start = opening
    return start


def delete(root, items):
    """Removes the listed methods; returns how many went and how many listed items stayed."""
    methods = [item for item in items if "::" in item["name"] and not item["outside"]]
    by_path = defaultdict(list)
    for item in methods:
        by_path[item["path"]].append(item)
    for path, found in by_path.items():
        lines = (root / path).read_text(errors="surrogateescape").split("\n")
        for item in sorted(found, key=lambda item: item["start"], reverse=True):
            start, end = first_line(lines, item["start"] - 1), item["end"]
            if end < len(lines) and not lines[end].strip():
                end += 1
            elif start and not lines[start - 1].strip():
                start -= 1
            del lines[start:end]
        (root / path).write_text("\n".join(lines), errors="surrogateescape")
    return len(methods), len(items) - len(methods)

use super::{Language, Reads, typescript};
use crate::unit::words;
use std::borrow::Cow;

type Bytes = std::ops::Range<usize>;

const VOID_TAGS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

fn find(source: &[u8], text: &str, from: usize) -> Option<usize> {
    source[from..]
        .windows(text.len())
        .position(|window| window == text.as_bytes())
        .map(|offset| from + offset)
}

fn blank(source: &[u8]) -> Vec<u8> {
    source
        .iter()
        .map(|byte| if *byte == b'\n' { b'\n' } else { b' ' })
        .collect()
}

fn script_only(source: &[u8]) -> Cow<'_, [u8]> {
    let mut code = blank(source);
    let mut from = 0;
    while let Some(at) = find(source, "<", from) {
        if source[at..].starts_with(b"<!--") {
            from = find(source, "-->", at).unwrap_or(source.len());
            continue;
        }
        let script = Tag::at(source, at)
            .filter(|tag| &source[tag.name.clone()] == b"script" && !tag.closing);
        let Some(tag) = script else {
            from = at + 1;
            continue;
        };
        from = tag.end;
        if !tag.self_closing {
            from = find(source, "</script>", tag.end).unwrap_or(source.len());
            code[tag.end..from].copy_from_slice(&source[tag.end..from]);
        }
    }
    Cow::Owned(code)
}

struct Tag {
    name: Bytes,
    end: usize,
    closing: bool,
    self_closing: bool,
}

impl Tag {
    fn at(source: &[u8], start: usize) -> Option<Tag> {
        let closing = source.get(start + 1) == Some(&b'/');
        let name = start + 1 + usize::from(closing);
        if source[start] != b'<' || !source.get(name)?.is_ascii_alphabetic() {
            return None;
        }
        let name_end = source[name..]
            .iter()
            .position(|byte| byte.is_ascii_whitespace() || matches!(byte, b'/' | b'>'))
            .map_or(source.len(), |offset| name + offset);
        let mut quote = None;
        let mut previous = b' ';
        let end = source[name_end..]
            .iter()
            .position(|&byte| {
                if quote.is_none() && previous == b'=' && matches!(byte, b'"' | b'\'') {
                    quote = Some(byte);
                } else if quote == Some(byte) {
                    quote = None;
                }
                if !byte.is_ascii_whitespace() {
                    previous = byte;
                }
                quote.is_none() && byte == b'>'
            })
            .map_or(source.len(), |offset| name_end + offset + 1);
        Some(Tag {
            name: name..name_end,
            end,
            closing,
            self_closing: source[..end].ends_with(b"/>"),
        })
    }

    // The HTML grammar ignores case and closes some tags by itself, so <Link> would be a void
    // element. Vue does neither: give every other tag a name of the same length it does not know.
    fn hide_name(&self, source: &[u8], code: &mut [u8]) {
        let name = &source[self.name.clone()];
        if VOID_TAGS.iter().any(|void| void.as_bytes() == name) {
            return;
        }
        let hidden = &mut code[self.name.clone()];
        match hidden {
            [only] => *only = b'x',
            [_, rest @ ..] => {
                rest[0] = b'-';
                rest.iter_mut()
                    .filter(|byte| !byte.is_ascii_alphanumeric())
                    .for_each(|byte| *byte = b'-');
            }
            [] => {}
        }
    }
}

fn hide_angles(source: &[u8], code: &mut [u8], range: Bytes) {
    for at in range {
        code[at] = match source[at] {
            b'<' | b'>' | b'&' => b'_',
            byte => byte,
        };
    }
}

fn template_only(source: &[u8]) -> Cow<'_, [u8]> {
    let mut code = blank(source);
    let (mut at, mut templates_open) = (0, 0usize);
    while at < source.len() {
        let inside = templates_open > 0;
        if source[at..].starts_with(b"<!--") {
            at = find(source, "-->", at).map_or(source.len(), |end| end + 3);
            continue;
        }
        if inside
            && source[at..].starts_with(b"{{")
            && let Some(end) = find(source, "}}", at)
        {
            hide_angles(source, &mut code, at..end + 2);
            at = end + 2;
            continue;
        }
        let Some(tag) = Tag::at(source, at) else {
            if inside {
                hide_angles(source, &mut code, at..at + 1);
            }
            at += 1;
            continue;
        };
        let name = &source[tag.name.clone()];
        let opens = !tag.closing && !tag.self_closing;
        if name == b"template" && opens {
            templates_open += 1;
        } else if !inside {
            let close = format!("</{}", String::from_utf8_lossy(name));
            let body = opens.then(|| find(source, &close, tag.end)).flatten();
            at = body.unwrap_or(tag.end);
            continue;
        }
        code[at..tag.end].copy_from_slice(&source[at..tag.end]);
        tag.hide_name(source, &mut code);
        if name == b"template" && tag.closing {
            templates_open -= 1;
        }
        at = tag.end;
        if name == b"svg" && opens {
            // One leaf, so drawings with the same structure are not copies of each other.
            let end = find(source, "</svg", at).unwrap_or(source.len());
            for (hidden, byte) in code[at..end].iter_mut().zip(&source[at..end]) {
                if !byte.is_ascii_whitespace() {
                    *hidden = b'_';
                }
            }
            at = end;
        }
    }
    Cow::Owned(code)
}

pub fn scripts() -> Language {
    Language {
        minified_line: None,
        prepare: script_only,
        ..typescript(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), &["vue"])
    }
}

pub fn templates() -> Language {
    Language {
        id: 2,
        dependencies: "node_modules",
        receiver: "",
        grammar: tree_sitter_html::LANGUAGE.into(),
        extensions: &["vue"],
        functions: &["element"],
        blocks: &["element"],
        variables: &[],
        literals: &[],
        names: &["quoted_attribute_value", "attribute_value", "text"],
        ignored: &["erroneous_end_tag"],
        returns: &[],
        closures: &[],
        called: &[],
        named_by: &[],
        skipped_files: &[".test.", ".spec.", ".min."],
        minified_line: None,
        headers: &["start_tag", "self_closing_tag", "end_tag"],
        fixed: &["tag_name", "attribute_name", "end_tag"],
        slots: &["#", "v-slot"],
        markup: true,
        prepare: template_only,
        reads,
    }
}

const NOT_STATE: [&str; 39] = [
    "true",
    "false",
    "null",
    "undefined",
    "typeof",
    "instanceof",
    "new",
    "in",
    "of",
    "as",
    "if",
    "else",
    "return",
    "const",
    "let",
    "void",
    "await",
    "async",
    "this",
    "Math",
    "Date",
    "JSON",
    "Object",
    "Array",
    "String",
    "Number",
    "Boolean",
    "Intl",
    "Promise",
    "Set",
    "Map",
    "parseInt",
    "parseFloat",
    "console",
    "window",
    "document",
    "Infinity",
    "NaN",
    "any",
];

fn is_name(word: &str) -> bool {
    word.starts_with(|c: char| c.is_alphabetic() || c == '_') && !NOT_STATE.contains(&word)
}

/// The words of an expression without quoted text, keeping what a template literal fills in.
fn expression_words(expression: &str) -> Vec<&str> {
    let mut kept: Vec<&str> = Vec::new();
    let mut quote = None;
    let mut filling: Option<usize> = None;
    let mut previous = "";
    for word in words(expression) {
        match (quote, filling) {
            (Some("`"), Some(0)) if word == "}" => filling = None,
            (Some("`"), Some(depth)) => {
                filling = Some(match word {
                    "{" => depth + 1,
                    "}" => depth - 1,
                    _ => depth,
                });
                kept.push(word);
            }
            (Some("`"), None) if word == "{" && previous.ends_with('$') => filling = Some(0),
            (Some(open), _) if open == word => quote = None,
            (Some(_), _) => {}
            (None, _) if matches!(word, "'" | "\"" | "`") => quote = Some(word),
            (None, _) => kept.push(word),
        }
        previous = word;
    }
    kept
}

fn read_expression(expression: &str, reads: &mut Reads) {
    let kept = expression_words(expression);
    let word = |at: Option<usize>| at.and_then(|at| kept.get(at)).copied().unwrap_or("");
    for arrow in (1..kept.len()).filter(|&at| kept[at] == "=" && word(Some(at + 1)) == ">") {
        let opens = match kept[arrow - 1] {
            ")" => kept[..arrow].iter().rposition(|word| *word == "("),
            _ => Some(arrow - 1),
        };
        let parameters = kept[opens.unwrap_or(0)..arrow].iter();
        reads
            .locals
            .extend(parameters.filter(|w| is_name(w)).map(|w| w.to_string()));
    }
    for (at, name) in kept.iter().enumerate().filter(|(_, word)| is_name(word)) {
        let before = word(at.checked_sub(1));
        let property = before == "." && word(at.checked_sub(2)) != ".";
        let key = word(Some(at + 1)) == ":" && matches!(before, "{" | ",");
        if !property && !key {
            reads.state.insert(name.to_string());
        }
    }
}

fn read_attribute(name: &str, value: Option<&str>, reads: &mut Reads) {
    let local = |text: &str, reads: &mut Reads| {
        let names = words(text).filter(|word| is_name(word));
        reads.locals.extend(names.map(str::to_string));
    };
    match (name, value) {
        ("v-for", Some(value)) => {
            let (item, list) = value
                .split_once(" in ")
                .or_else(|| value.split_once(" of "))
                .unwrap_or(("", value));
            local(item, reads);
            read_expression(list, reads);
        }
        (_, Some(value)) if name.starts_with('#') || name.starts_with("v-slot") => {
            local(value, reads)
        }
        (_, Some(value)) if name.starts_with([':', '@']) || name.starts_with("v-") => {
            read_expression(value, reads)
        }
        (_, None) if name.starts_with(':') => read_expression(&name[1..], reads),
        _ => {}
    }
}

fn attributes(tag: &str) -> Vec<(&str, Option<&str>)> {
    let mut found = Vec::new();
    let mut rest = tag.trim_start();
    while !rest.is_empty() {
        let length = rest
            .find(|c: char| c.is_whitespace() || "=/>".contains(c))
            .unwrap_or(rest.len());
        let (name, after) = rest.split_at(length);
        let assigned = after.trim_start().strip_prefix('=').map(str::trim_start);
        let quoted = assigned.and_then(|text| {
            let quote = text.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            text[1..].split_once(quote)
        });
        if !name.is_empty() {
            found.push((name, quoted.map(|(value, _)| value)));
        }
        rest = match quoted {
            Some((_, after)) => after.trim_start(),
            None => after.trim_start_matches(|c: char| c.is_whitespace() || "=/>".contains(c)),
        };
    }
    found
}

/// Import statements, each as the names it brings in and its text up to the path.
fn imports(file: &str) -> Vec<(Vec<&str>, &str)> {
    let mut found = Vec::new();
    for (start, _) in file.match_indices("import ") {
        let starts_line = start == 0 || file[..start].ends_with('\n');
        let Some(length) = file[start..].find(" from ").filter(|_| starts_line) else {
            continue;
        };
        let statement = &file[start..start + length];
        let names = words(&statement["import ".len()..])
            .filter(|word| is_name(word) && *word != "type")
            .collect();
        found.push((names, statement));
    }
    found
}

fn reads(markup: &str, file: &str) -> Reads {
    let mut reads = Reads::default();
    let source = markup.as_bytes();
    let mut at = 0;
    while at < source.len() {
        if source[at..].starts_with(b"<!--") {
            at = find(source, "-->", at).unwrap_or(source.len());
        } else if source[at..].starts_with(b"{{") {
            let end = find(source, "}}", at).unwrap_or(source.len());
            read_expression(&markup[at + 2..end], &mut reads);
            at = end;
        } else if let Some(tag) = Tag::at(source, at) {
            for (name, value) in attributes(&markup[tag.name.end..tag.end]) {
                read_attribute(name, value, &mut reads);
            }
            at = tag.end;
        } else {
            at += 1;
        }
    }
    reads.state = &reads.state - &reads.locals;
    let uses = |text: &str, name: &str| words(text).filter(|word| *word == name).count();
    for (names, statement) in imports(file) {
        for name in &names {
            reads.state.remove(*name);
        }
        let only_here = |name: &str| {
            let inside = uses(markup, name);
            inside > 0 && uses(file, name) == inside + uses(statement, name)
        };
        if !names.is_empty() && names.iter().all(|name| only_here(name)) {
            reads.own_imports += 1;
        }
    }
    reads
}

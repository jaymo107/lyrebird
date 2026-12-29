use super::{Declarations, DeclaredClass, Import, Language, Reads, exports, typescript};
use crate::unit::words;
use std::borrow::Cow;
use std::collections::HashMap;
use tree_sitter::Node;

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
        lists: &[],
        reflowed: &["text", "attribute_value"],
        names: &["quoted_attribute_value", "attribute_value", "text"],
        ignored: &["erroneous_end_tag"],
        comments: &["comment"],
        returns: &[],
        calls: &[],
        expressions: &[],
        reexports: &[],
        closures: &[],
        called: &[],
        callees: &[],
        parameters: &[],
        unaligned: &[],
        named_arguments: &[],
        constants: &[],
        bodiless: &[],
        specifiers: &[],
        lists_every_function: false,
        named_by: &[],
        assigns: &[],
        through: &[],
        bases: &[],
        skipped_files: &[".test.", ".spec.", ".min."],
        minified_line: None,
        headers: &["start_tag", "self_closing_tag", "end_tag"],
        fixed: &["tag_name", "attribute_name", "end_tag"],
        slots: &["#", "v-slot"],
        traits: None,
        markup: true,
        prepare: template_only,
        imports,
        reads,
        declarations: None,
    }
}

const NOT_STATE: [&str; 51] = [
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
    "function",
    "delete",
    "isFinite",
    "isNaN",
    "encodeURI",
    "encodeURIComponent",
    "decodeURI",
    "decodeURIComponent",
    "RegExp",
    "BigInt",
    "Symbol",
    "Error",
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

fn imports(file: &str) -> Vec<Import> {
    let mut uses: HashMap<&str, usize> = HashMap::new();
    for word in words(file) {
        *uses.entry(word).or_default() += 1;
    }
    let mut found = Vec::new();
    for (start, _) in file.match_indices("import ") {
        let starts_line = start == 0 || file[..start].ends_with('\n');
        if !starts_line {
            continue;
        }
        let Some(length) = file[start..].find(" from ") else {
            break;
        };
        let brought = || words(&file[start + "import ".len()..start + length]);
        let names = brought().filter(|word| is_name(word) && *word != "type");
        found.push(
            names
                .map(|name| {
                    let here = brought().filter(|word| *word == name).count();
                    (name.to_string(), uses[name] - here)
                })
                .collect(),
        );
    }
    found
}

fn reads(markup: &str, imports: &[Import]) -> Reads {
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
    let inside = |name: &str| words(markup).filter(|word| *word == name).count();
    for import in imports {
        for (name, _) in import {
            reads.state.remove(name);
        }
        let only_here = |(name, uses): &(String, usize)| *uses > 0 && inside(name) == *uses;
        if !import.is_empty() && import.iter().all(only_here) {
            reads.own_imports += 1;
        }
    }
    reads
}

const GLOBS: [&str; 3] = [
    "import.meta.glob(",
    "import.meta.globEager(",
    "require.context(",
];
const PATH_STARTS: [&str; 4] = ["./", "../", "@/", "~/"];
const SHORTEST_BUILT_WORD: usize = 4;
const MOST_INTERPOLATED: usize = 200;

/// What `unused` needs from a script or a component: the component itself, the folders files
/// are loaded from without being named, and the words names are built from.
pub fn declarations(path: &str, root: Node, source: &[u8]) -> Declarations {
    let text = String::from_utf8_lossy(source);
    let mut found = Declarations::default();
    if !path.ends_with(".vue") && !path.ends_with(".d.ts") {
        found.functions = exports::exported(root, source);
    }
    found.sources = exports::sources(root, source);
    let name = component_name(path);
    // `[slug].vue` is a route parameter, which the router fills in and nothing names.
    if path.ends_with(".vue") && !name.contains('[') {
        found.classes.push(component(name, &text));
    }
    found.imported = imported_by_file_name(&text);
    found.loaded = loaded_folders(path, &text);
    found.built = built_words(&text);
    found
}

fn component(name: String, text: &str) -> DeclaredClass {
    DeclaredClass {
        full_name: name.clone(),
        listable: Some(("component", (1, text.lines().count().max(1)))),
        named_by_file: true,
        name,
        ..DeclaredClass::default()
    }
}

/// The file's name up to its first dot, as `Editor` for `Editor.client.vue`, or its folder's for
/// `index.vue`.
fn component_name(path: &str) -> String {
    let mut parts = path.rsplit('/');
    let file = parts.next().unwrap_or_default();
    let stem = file.split('.').next().unwrap_or(file);
    match (stem, parts.next()) {
        ("index", Some(folder)) if !folder.is_empty() => folder.to_string(),
        _ => stem.to_string(),
    }
}

/// The components a file names by their file, as in `import Card from './Card.vue'`.
fn imported_by_file_name(text: &str) -> Vec<String> {
    text.match_indices(".vue")
        .filter(|(at, _)| text[at + 4..].starts_with(['\'', '"', '`']))
        .map(|(at, _)| {
            let start = text[..at]
                .rfind(['\'', '"', '`'])
                .map_or(0, |quote| quote + 1);
            component_name(&text[start..at + 4])
        })
        .collect()
}

fn loaded_folders(path: &str, text: &str) -> Vec<String> {
    let mut folders = Vec::new();
    for call in GLOBS {
        for (at, _) in text.match_indices(call) {
            let after = text[at + call.len()..]
                .trim_start()
                .trim_start_matches('[')
                .trim_start();
            let Some(pattern) = quoted(after) else {
                continue;
            };
            match call.starts_with("require") {
                true => folders.push(fixed_folder(&format!("{pattern}/"), path)),
                false => folders.push(fixed_folder(pattern, path)),
            }
        }
    }
    for (at, quote) in quotes(text) {
        let after = &text[at + 1..];
        if PATH_STARTS.iter().any(|start| after.starts_with(start))
            && let Some(start) = built_path(after, quote)
        {
            folders.push(fixed_folder(start, path));
        }
    }
    folders
}

fn quotes(text: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    text.char_indices()
        .filter(|(_, c)| matches!(c, '\'' | '"' | '`'))
}

/// What a string says, when `text` starts with its opening quote.
fn quoted(text: &str) -> Option<&str> {
    let quote = text
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"' | '`'))?;
    let inside = &text[1..];
    inside.find([quote, '\n']).map(|end| &inside[..end])
}

/// The start of a path that is finished at run time: before a `${`, or before a `+`.
fn built_path(after: &str, quote: char) -> Option<&str> {
    let end = after.find([quote, '\n'])?;
    let interpolated = after[..end].find("${").filter(|_| quote == '`');
    if let Some(at) = interpolated {
        return Some(&after[..at]);
    }
    let closed = after[end..].starts_with(quote);
    let joined = after[end + 1..].trim_start().starts_with('+');
    (closed && joined).then(|| &after[..end])
}

/// The folder a path or glob always starts with, lowercased. Nothing fixed in a path that starts
/// with `.` means the file's own folder, and nothing fixed in any other means every folder (`""`).
fn fixed_folder(pattern: &str, path: &str) -> String {
    let fixed = pattern.split(['*', '{']).next().unwrap_or_default();
    let folder = fixed.rsplit_once('/').map_or("", |split| split.0);
    let mut segments = folder
        .split('/')
        .filter(|segment| !matches!(*segment, "" | "." | ".."))
        .skip_while(|segment| segment.starts_with(['@', '~']))
        .peekable();
    if segments.peek().is_none() {
        let own = path.rsplit_once('/').map_or("", |split| split.0);
        return match pattern.starts_with('.') {
            true => own.to_lowercase(),
            false => String::new(),
        };
    }
    segments.collect::<Vec<_>>().join("/").to_lowercase()
}

/// `icon` in `` `icon-${name}` `` and `'icon-' + name`, `fieldtype` in `` `${kind}-fieldtype` ``.
fn built_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    for (at, _) in text.match_indices("${") {
        words.push(word_before(&text[..at]));
        let rest = &text[at + 2..];
        if let Some(end) = closing_brace(rest) {
            words.push(word_after(&rest[end + 1..]));
        }
    }
    for (at, _) in text.match_indices('+') {
        let left = text[..at].trim_end();
        if left.ends_with(['\'', '"', '`']) {
            words.push(word_before(&left[..left.len() - 1]));
        }
        let right = text[at + 1..].trim_start();
        if right.starts_with(['\'', '"', '`']) {
            words.push(word_after(&right[1..]));
        }
    }
    words.retain(|word| word.chars().filter(|c| c.is_alphabetic()).count() >= SHORTEST_BUILT_WORD);
    words
}

fn in_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_')
}

fn word_before(text: &str) -> String {
    let start = text
        .char_indices()
        .rev()
        .find(|(_, c)| !in_word(*c))
        .map_or(0, |(at, c)| at + c.len_utf8());
    text[start..].to_string()
}

fn word_after(text: &str) -> String {
    let end = text.find(|c| !in_word(c)).unwrap_or(text.len());
    text[..end].to_string()
}

/// Where the `}` that closes a `${` is, in the text after it. An expression longer than a line or
/// two is not looked for, so that an unclosed one costs nothing.
fn closing_brace(text: &str) -> Option<usize> {
    let mut open = 0usize;
    for (at, c) in text.char_indices().take(MOST_INTERPOLATED) {
        match c {
            '{' => open += 1,
            '}' if open == 0 => return Some(at),
            '}' => open -= 1,
            _ => {}
        }
    }
    None
}

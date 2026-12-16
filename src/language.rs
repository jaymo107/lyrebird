use std::borrow::Cow;
use std::path::Path;

pub type ChildOf = (&'static str, &'static str);

pub struct Language {
    pub id: u64,
    pub dependencies: &'static str,
    pub receiver: &'static str,
    pub grammar: tree_sitter::Language,
    pub extensions: &'static [&'static str],
    pub functions: &'static [&'static str],
    pub blocks: &'static [&'static str],
    pub variables: &'static [&'static str],
    pub literals: &'static [&'static str],
    pub names: &'static [&'static str],
    pub ignored: &'static [&'static str],
    pub returns: &'static [&'static str],
    pub closures: &'static [&'static str],
    pub called: &'static [ChildOf],
    pub named_by: &'static [ChildOf],
    pub skipped_files: &'static [&'static str],
    pub headers: &'static [&'static str],
    pub fixed: &'static [&'static str],
    pub slots: &'static [&'static str],
    pub markup: bool,
    pub prepare: fn(&[u8]) -> Cow<[u8]>,
}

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

fn vue_script(source: &[u8]) -> Cow<'_, [u8]> {
    let tag_end = |from: usize| {
        let mut quoted = false;
        source[from..]
            .iter()
            .position(|byte| {
                quoted ^= *byte == b'"';
                *byte == b'>' && !quoted
            })
            .map(|offset| from + offset)
    };
    let mut code = blank(source);
    let mut from = 0;
    while let Some(start) = find(source, "<script", from).and_then(tag_end) {
        let end = find(source, "</script>", start).unwrap_or(source.len());
        code[start + 1..end].copy_from_slice(&source[start + 1..end]);
        from = end;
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

fn vue_template(source: &[u8]) -> Cow<'_, [u8]> {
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

fn php() -> Language {
    Language {
        id: 0,
        dependencies: "vendor",
        receiver: "$this",
        grammar: tree_sitter_php::LANGUAGE_PHP.into(),
        extensions: &["php"],
        functions: &["method_declaration", "function_definition"],
        blocks: &["compound_statement"],
        variables: &["variable_name"],
        literals: &[
            "string",
            "encapsed_string",
            "heredoc",
            "nowdoc",
            "integer",
            "float",
        ],
        names: &["name", "qualified_name"],
        ignored: &[
            "comment",
            "attribute_list",
            "php_tag",
            "text",
            "php_end_tag",
        ],
        returns: &["return_statement"],
        closures: &["anonymous_function"],
        called: &[],
        named_by: &[],
        skipped_files: &[],
        headers: &[],
        fixed: &[],
        slots: &[],
        markup: false,
        prepare: |source| Cow::Borrowed(source),
    }
}

fn typescript(grammar: tree_sitter::Language, extensions: &'static [&'static str]) -> Language {
    Language {
        id: 1,
        dependencies: "node_modules",
        receiver: "this",
        grammar,
        extensions,
        functions: &[
            "function_declaration",
            "function_expression",
            "generator_function_declaration",
            "generator_function",
            "method_definition",
            "arrow_function",
        ],
        blocks: &["statement_block", "program"],
        variables: &[
            "identifier",
            "shorthand_property_identifier",
            "shorthand_property_identifier_pattern",
        ],
        literals: &["string", "template_string", "number", "regex", "jsx_text"],
        names: &[
            "property_identifier",
            "private_property_identifier",
            "type_identifier",
            "predefined_type",
        ],
        ignored: &[
            "comment",
            "html_comment",
            "hash_bang_line",
            "import_statement",
            "import_alias",
            "empty_statement",
            "decorator",
        ],
        returns: &["return_statement"],
        closures: &[],
        called: &[
            ("call_expression", "function"),
            ("new_expression", "constructor"),
            ("jsx_opening_element", "name"),
            ("jsx_self_closing_element", "name"),
        ],
        named_by: &[
            ("variable_declarator", "name"),
            ("pair", "key"),
            ("public_field_definition", "name"),
            ("assignment_expression", "left"),
        ],
        skipped_files: &[".test.", ".spec.", ".min."],
        headers: &[],
        fixed: &[],
        slots: &[],
        markup: false,
        prepare: |source| Cow::Borrowed(source),
    }
}

fn vue_scripts() -> Language {
    Language {
        prepare: vue_script,
        ..typescript(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), &["vue"])
    }
}

fn vue_templates() -> Language {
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
        headers: &["start_tag", "self_closing_tag", "end_tag"],
        fixed: &["tag_name", "attribute_name", "end_tag"],
        slots: &["#", "v-slot"],
        markup: true,
        prepare: vue_template,
    }
}

pub fn all() -> Vec<Language> {
    vec![
        php(),
        typescript(
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            &["ts", "mts", "cts"],
        ),
        typescript(
            tree_sitter_typescript::LANGUAGE_TSX.into(),
            &["tsx", "jsx", "js", "mjs", "cjs"],
        ),
        vue_scripts(),
        vue_templates(),
    ]
}

pub fn for_path<'a>(
    languages: &'a [Language],
    path: &Path,
) -> impl Iterator<Item = &'a Language> + Clone {
    let extension = path.extension().unwrap_or_default().to_owned();
    languages.iter().filter(move |language| {
        language
            .extensions
            .iter()
            .any(|known| extension.as_os_str() == *known)
    })
}

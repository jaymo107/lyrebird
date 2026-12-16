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
    pub minified_line: Option<usize>,
    pub embedded_in: Option<(&'static str, &'static str)>,
}

impl Language {
    pub fn skips(&self, path: &Path) -> bool {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if self.skipped_files.iter().any(|part| name.contains(part)) {
            return true;
        }
        self.minified_line.is_some_and(|limit| {
            std::fs::read(path).is_ok_and(|source| {
                let lines = source.iter().filter(|byte| **byte == b'\n').count() + 1;
                source.len() / lines > limit
            })
        })
    }

    pub fn code<'a>(&self, source: &'a [u8]) -> Cow<'a, [u8]> {
        let Some((open, close)) = self.embedded_in else {
            return Cow::Borrowed(source);
        };
        let find = |text: &str, from: usize| {
            source[from..]
                .windows(text.len())
                .position(|window| window == text.as_bytes())
                .map(|offset| from + offset)
        };
        let tag_end = |from: usize| {
            let mut quote = None;
            source[from..]
                .iter()
                .position(|byte| {
                    match quote {
                        Some(open) if open == *byte => quote = None,
                        None if matches!(byte, b'"' | b'\'') => quote = Some(*byte),
                        _ => {}
                    }
                    *byte == b'>' && quote.is_none()
                })
                .map(|offset| from + offset)
        };
        let mut code: Vec<u8> = source
            .iter()
            .map(|byte| if *byte == b'\n' { b'\n' } else { b' ' })
            .collect();
        let mut from = 0;
        while let Some(tag) = find("<", from) {
            from = tag + 1;
            if source[tag..].starts_with(b"<!--") {
                from = find("-->", tag).unwrap_or(source.len());
                continue;
            }
            let name_ends = source
                .get(tag + open.len())
                .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'>');
            if !source[tag..].starts_with(open.as_bytes()) || !name_ends {
                continue;
            }
            let Some(start) = tag_end(tag) else {
                break;
            };
            from = start + 1;
            if source[start - 1] == b'/' {
                continue;
            }
            let end = find(close, from).unwrap_or(source.len());
            code[from..end].copy_from_slice(&source[from..end]);
            from = end;
        }
        Cow::Owned(code)
    }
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
        minified_line: None,
        embedded_in: None,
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
        minified_line: Some(300),
        embedded_in: None,
    }
}

fn vue() -> Language {
    Language {
        embedded_in: Some(("<script", "</script>")),
        minified_line: None,
        ..typescript(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), &["vue"])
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
        vue(),
    ]
}

pub fn for_path<'a>(languages: &'a [Language], path: &Path) -> Option<&'a Language> {
    let extension = path.extension()?;
    languages
        .iter()
        .find(|language| language.extensions.iter().any(|known| extension == *known))
}

mod php;
mod vue;

use crate::unit::Class;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::Path;

pub type ChildOf = (&'static str, &'static str);
pub type ReadClasses = fn(tree_sitter::Node, &[u8]) -> Vec<Class>;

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
    pub headers: &'static [&'static str],
    pub fixed: &'static [&'static str],
    pub slots: &'static [&'static str],
    pub markup: bool,
    pub prepare: fn(&[u8]) -> Cow<[u8]>,
    pub imports: fn(&str) -> Vec<Import>,
    pub reads: fn(&str, &[Import]) -> Reads,
    /// Reads a file's classes, in a language whose classes can share methods through a trait.
    pub traits: Option<ReadClasses>,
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
}

/// The names one import brings in, and how often the rest of the file uses each.
pub type Import = Vec<(String, usize)>;

/// What a piece of markup takes from the file around it.
#[derive(Default)]
pub struct Reads {
    pub state: BTreeSet<String>,
    pub locals: BTreeSet<String>,
    pub own_imports: usize,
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
        headers: &[],
        fixed: &[],
        slots: &[],
        markup: false,
        prepare: |source| Cow::Borrowed(source),
        imports: |_| Vec::new(),
        reads: |_, _| Reads::default(),
        traits: Some(php::classes),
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
        headers: &[],
        fixed: &[],
        slots: &[],
        markup: false,
        prepare: |source| Cow::Borrowed(source),
        imports: |_| Vec::new(),
        reads: |_, _| Reads::default(),
        traits: None,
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
        vue::scripts(),
        vue::templates(),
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

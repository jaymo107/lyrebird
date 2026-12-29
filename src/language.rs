pub mod apart;
mod exports;
mod php;
mod vue;

use crate::unit::Class;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::Path;
use tree_sitter::Node;

pub type ChildOf = (&'static str, &'static str);
pub type ReadClasses = fn(tree_sitter::Node, &[u8]) -> Vec<Class>;

/// A function or method that nothing local to its file excuses from being `unused`.
pub struct Declared {
    pub name: String,
    pub class: Option<usize>,
    pub lines: (usize, usize),
    pub private: bool,
    pub protected: bool,
    /// The property this would be the getter or setter of, spelled as `Class::properties` are.
    pub accesses: Option<String>,
    /// A TypeScript or JavaScript `export`, which other files import.
    pub exported: bool,
}

#[derive(Default)]
pub struct DeclaredClass {
    pub name: String,
    /// The name with its namespace.
    pub full_name: String,
    /// What it extends, which is also among its `parents`.
    pub extends: Vec<String>,
    pub parents: Vec<String>,
    /// `parents` again, each with its namespace as the file's `use` lines give it.
    pub qualified: Vec<String>,
    pub contracts: Vec<String>,
    pub properties: Vec<String>,
    /// Every method a subclass could override, with or without a body.
    pub methods: Vec<String>,
    pub is_trait: bool,
    /// It carries an attribute, which usually registers it, and what is built on it, with something.
    pub attributed: bool,
    /// `class`, `trait`, `interface` or `enum` and its lines, unless its own file excuses it.
    pub listable: Option<(&'static str, (usize, usize))>,
    /// Its name is its file's, so its own file need not write it.
    pub named_by_file: bool,
}

#[derive(Default)]
pub struct Declarations {
    pub functions: Vec<Declared>,
    pub classes: Vec<DeclaredClass>,
    /// Names that quoted strings start with.
    pub strings: Vec<String>,
    /// `render` where a file calls `'render'.$kind` by name, so `renderTable` is called too.
    pub prefixes: Vec<String>,
    /// The file calls something by a name it builds, such as `$object->$method()`.
    pub dynamic: bool,
    /// `Proxy` where a file builds a name as `$model.'Proxy'`.
    pub endings: Vec<String>,
    /// `on` and `Saved` where a file builds `'on'.$event.'Saved'`.
    pub pairs: Vec<(String, String)>,
    /// Method names it asks for or calls by name: `method_exists($this, 'afterSave')`.
    pub called: Vec<String>,
    /// Classes whose subclasses something looks for, such as the `Plugin` in `isSubclassOf(Plugin::class)`.
    pub registered: Vec<String>,
    /// Folders a file finds classes in without naming them, such as `ai/tools`.
    pub searched: Vec<String>,
    /// Components a script names by their file, such as `Card` in `'./Card.vue'`.
    pub imported: Vec<String>,
    /// Folders a script loads components from without naming them, such as `pages`; `""` is every folder.
    pub loaded: Vec<String>,
    /// Word fragments a script joins to a computed part, such as `icon` in `'icon-' + name`.
    pub built: Vec<String>,
    /// Every module a script imports, re-exports, requires or `import()`s, as written.
    pub sources: Vec<String>,
}

pub fn is_library(repository: &Path) -> bool {
    std::fs::read(repository.join("composer.json"))
        .is_ok_and(|manifest| php::unused::is_library(&manifest))
}

/// Whether a `package.json` is for a package others install, so they may import what it exports.
pub use exports::{FORWARD, WHOLE, is_published};
pub use php::unused::{may_be_called_from_outside, named_in_config};
pub use php::vendor::{Vendor, folder as composer_folder, is_vendor_dir, outline, stem};

pub type Declare = fn(&str, Node, &[u8]) -> Declarations;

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
    /// List literals, whose literal items a caller can pass in.
    pub lists: &'static [&'static str],
    /// Text a formatter may re-wrap, where one space means the same as many.
    pub reflowed: &'static [&'static str],
    pub names: &'static [&'static str],
    pub ignored: &'static [&'static str],
    pub comments: &'static [&'static str],
    pub returns: &'static [&'static str],
    /// Calls, and the statements that can be nothing but one.
    pub calls: &'static [&'static str],
    pub expressions: &'static [&'static str],
    /// What passes on another file's names when it has a `source`.
    pub reexports: &'static [&'static str],
    pub closures: &'static [&'static str],
    /// A `switch` and its cases, and the `if` and `else` pieces of a chain of them.
    pub switches: &'static [&'static str],
    pub cases: &'static [&'static str],
    pub ifs: &'static [&'static str],
    pub elses: &'static [&'static str],
    /// Statements after which control does not fall into the next case.
    pub exits: &'static [&'static str],
    /// Names that stand for one fixed value, such as `Status::OPEN`.
    pub constants: &'static [&'static str],
    pub called: &'static [ChildOf],
    pub named_by: &'static [ChildOf],
    /// What gives variables a value, with the field that names them.
    pub assigns: &'static [ChildOf],
    /// Writing through these changes what a variable points at, not the variable.
    pub through: &'static [&'static str],
    /// Writing to these changes the variable they start with.
    pub bases: &'static [&'static str],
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
    /// What `unused` checks, for the languages it reads.
    pub declarations: Option<Declare>,
}

/// The average misses a compiler's output, such as dart2js: mostly short lines, a few of them
/// megabytes long. The longest hand-written line seen in public projects is about 9,000 bytes.
const LONGEST_LINE: usize = 20_000;

impl Language {
    pub fn skips(&self, path: &Path) -> bool {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if self.skipped_files.iter().any(|part| name.contains(part)) {
            return true;
        }
        if self.minified_line.is_none() {
            return false;
        }
        in_locale_folder(path)
            || std::fs::read(path).is_ok_and(|s| self.minified(&s) || bundled(&s))
    }

    pub fn minified(&self, source: &[u8]) -> bool {
        self.minified_line.is_some_and(|limit| {
            let (mut lines, mut longest) = (0, 0);
            for line in source.split(|byte| *byte == b'\n') {
                lines += 1;
                longest = longest.max(line.len());
            }
            source.len() / lines > limit || longest > LONGEST_LINE
        })
    }
}

/// A translation table such as `l10n/da.js` or `locales/es_MX.ts`: generated by a translation service.
fn in_locale_folder(path: &Path) -> bool {
    let in_folder = path.parent().and_then(Path::file_name).is_some_and(|name| {
        let name = name.to_string_lossy().to_lowercase();
        ["l10n", "i18n", "locale", "locales", "lang", "translations"].contains(&name.as_str())
    });
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut parts = stem.split(['_', '-']);
    let language = parts.next().unwrap_or_default();
    in_folder
        && (2..=3).contains(&language.len())
        && language.bytes().all(|byte| byte.is_ascii_lowercase())
        && parts.all(|part| {
            (2..=4).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_alphabetic())
        })
}

/// A copy of someone else's library: its banner comment, which minifiers keep, names a release
/// such as `v1.2.3`. A banner with only a licence tag is the project's own file header.
fn bundled(source: &[u8]) -> bool {
    let end = source
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'\n')
        .nth(9)
        .map_or(source.len(), |(at, _)| at);
    let head = String::from_utf8_lossy(&source[..end]);
    ["/*!", "@preserve", "@license"]
        .iter()
        .any(|marker| head.contains(marker))
        && head
            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .any(|word| {
                let mut parts = word.trim_matches('.').split('.');
                parts
                    .by_ref()
                    .take(3)
                    .filter(|part| !part.is_empty())
                    .count()
                    == 3
            })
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
        lists: &["array_creation_expression"],
        reflowed: &["text"],
        names: &["name", "qualified_name"],
        ignored: &[
            "comment",
            "attribute_list",
            "php_tag",
            "text",
            "php_end_tag",
        ],
        comments: &["comment"],
        returns: &["return_statement"],
        calls: &[
            "function_call_expression",
            "member_call_expression",
            "nullsafe_member_call_expression",
            "scoped_call_expression",
        ],
        expressions: &["expression_statement"],
        reexports: &[],
        closures: &["anonymous_function"],
        switches: &["switch_statement"],
        cases: &["case_statement"],
        ifs: &["if_statement", "else_if_clause"],
        elses: &["else_clause"],
        exits: &["break_statement", "return_statement", "continue_statement"],
        constants: &["class_constant_access_expression"],
        called: &[],
        named_by: &[],
        assigns: &[
            ("assignment_expression", "left"),
            ("augmented_assignment_expression", "left"),
            ("reference_assignment_expression", "left"),
            ("update_expression", "argument"),
        ],
        through: &[
            "member_access_expression",
            "nullsafe_member_access_expression",
            "scoped_property_access_expression",
        ],
        // An array is a value, so writing one element changes the variable.
        bases: &["subscript_expression"],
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
        declarations: Some(php::unused::declarations),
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
        lists: &["array"],
        reflowed: &["jsx_text"],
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
        comments: &["comment", "html_comment"],
        returns: &["return_statement"],
        calls: &["call_expression"],
        expressions: &["expression_statement"],
        reexports: &["export_statement"],
        closures: &[],
        switches: &["switch_statement"],
        cases: &["switch_case"],
        ifs: &["if_statement"],
        elses: &["else_clause"],
        exits: &[
            "break_statement",
            "return_statement",
            "throw_statement",
            "continue_statement",
        ],
        constants: &[],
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
        assigns: &[
            ("variable_declarator", "name"),
            ("assignment_expression", "left"),
            ("augmented_assignment_expression", "left"),
            ("update_expression", "argument"),
        ],
        through: &["member_expression", "subscript_expression"],
        bases: &[],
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
        declarations: Some(vue::declarations),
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

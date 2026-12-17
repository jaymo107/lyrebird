//! What `unused` needs to know about PHP: what is declared, and what may be called without being named.

use super::super::{Declarations, Declared, DeclaredClass};
use std::collections::HashMap;
use tree_sitter::Node;

const CLASSES: [&str; 5] = [
    "class_declaration",
    "anonymous_class",
    "trait_declaration",
    "interface_declaration",
    "enum_declaration",
];
/// Folders whose classes and methods a framework or tool finds by itself. `overrides` holds edited
/// copies of dependency files, which the dependency calls.
const LOADED_FOLDERS: [&str; 12] = [
    "bootstrap",
    "config",
    "database",
    "docs",
    "example",
    "install",
    "listeners",
    "migrations",
    "overrides",
    "seeds",
    "stubs",
    "examples",
];
const DYNAMIC_FUNCTIONS: [&str; 3] = ["method_exists", "call_user_func", "call_user_func_array"];
const OUTSIDE_HOOKS: [&str; 7] = [
    "updated",
    "updating",
    "hydrate",
    "dehydrate",
    "boot",
    "initialize",
    "routeNotificationFor",
];

/// Livewire, Filament and Laravel's tests call these with the trait's own name on the end.
const TRAIT_HOOKS: [&str; 13] = [
    "hydrate",
    "dehydrate",
    "booted",
    "updating",
    "updated",
    "rendering",
    "rendered",
    "exception",
    "call",
    "queryString",
    "setUp",
    "tearDown",
    "cache",
];
/// Eloquent calls these on an observer.
const MODEL_EVENTS: [&str; 15] = [
    "retrieved",
    "creating",
    "created",
    "updating",
    "updated",
    "saving",
    "saved",
    "deleting",
    "deleted",
    "trashed",
    "forceDeleting",
    "forceDeleted",
    "restoring",
    "restored",
    "replicating",
];

/// `get`, `set` and `is` would hide every accessor, so shorter prefixes than this are ignored.
const SHORTEST_PREFIX: usize = 4;

#[derive(Default)]
struct Walk {
    found: Declarations,
    dynamic: bool,
    /// What the file's `use` lines make each short name stand for.
    imports: HashMap<String, String>,
    namespace: String,
}

pub fn declarations(path: &str, root: Node, source: &[u8]) -> Declarations {
    let mut walk = Walk::default();
    visit(root, None, source, &mut walk);
    let mut found = walk.found;
    if loaded_by_folder(path) {
        found.functions.clear();
    }
    if walk.dynamic {
        found.functions.retain(|function| function.class.is_none());
    } else {
        found.prefixes.clear();
    }
    found
}

pub fn is_library(manifest: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(manifest)
        .is_ok_and(|manifest| manifest["type"] == "library")
}

/// Plugin and module hosts: code here is there to be called by code that is not in the repository.
pub fn may_be_called_from_outside(path: &str) -> bool {
    let folders = format!("/{path}");
    ["/lib/public/", "/modules/", "/extensions/"]
        .iter()
        .any(|folder| folders.to_lowercase().contains(folder))
}

fn loaded_by_folder(path: &str) -> bool {
    let path = path.to_lowercase();
    let folders = path.rsplit_once('/').map_or("", |split| split.0);
    folders
        .split('/')
        .any(|folder| LOADED_FOLDERS.contains(&folder))
        || format!("{folders}/").contains("resources/views/")
}

/// `$scheme_id` is the property behind `getSchemeId`.
fn spelling(name: &str) -> String {
    name.replace(['$', '_'], "").to_lowercase()
}

fn after<'a>(name: &'a str, prefix: &str) -> Option<&'a str> {
    name.strip_prefix(prefix)
        .filter(|rest| rest.starts_with(char::is_uppercase))
}

/// `hydrateSendsMail` and `getSendsMailForms` in `trait SendsMail`.
fn named_for_its_trait(name: &str, class: &str) -> bool {
    TRAIT_HOOKS
        .iter()
        .any(|hook| name.strip_prefix(hook) == Some(class))
        || name
            .strip_prefix("get")
            .and_then(|rest| rest.strip_suffix("Forms"))
            == Some(class)
}

fn called_by_the_framework(name: &str, class: &DeclaredClass) -> bool {
    let wraps = |prefix, suffix| after(name, prefix).is_some_and(|rest| rest.ends_with(suffix));
    // PHP ignores capitals in method names, so Eloquent finds `getAvatarattribute` too.
    let attribute = |prefix| {
        after(name, prefix).is_some_and(|rest| rest.to_ascii_lowercase().ends_with("attribute"))
    };
    name == "handle"
        || after(name, "scope").is_some()
        || after(name, "on").is_some()
        || attribute("get")
        || attribute("set")
        || wraps("create", "Driver")
        || wraps("prepare", "Rule")
        // Livewire reads `getTotalProperty` as `$this->total`.
        || wraps("get", "Property")
        || class.is_trait
            && (["boot", "initialize", "mount"]
                .iter()
                .any(|prefix| after(name, prefix).is_some())
                || named_for_its_trait(name, &class.name))
        || class.name.ends_with("Observer") && MODEL_EVENTS.contains(&name)
}

fn text<'a>(node: Node, source: &'a [u8]) -> std::borrow::Cow<'a, str> {
    String::from_utf8_lossy(&source[node.byte_range()])
}

fn children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

fn named(node: Node) -> Vec<Node> {
    let mut names = children(node);
    names.retain(|child| matches!(child.kind(), "name" | "qualified_name" | "relative_name"));
    names
}

fn short_names(node: Node, source: &[u8]) -> impl Iterator<Item = String> {
    named(node).into_iter().map(move |child| {
        let name = text(child, source);
        name.rsplit('\\').next().unwrap_or_default().to_string()
    })
}

/// Adds what each short name of `use A\B as C, D\{E, F};` stands for.
fn import(statement: &str, imports: &mut HashMap<String, String>) {
    let list = statement.trim_start_matches("use").trim_end_matches(';');
    let (prefix, list) = list.split_once('{').unwrap_or(("", list));
    for clause in list.trim_end_matches('}').split(',') {
        let mut words = clause.split_whitespace();
        let Some(name) = words.next() else { continue };
        let short = name.rsplit('\\').next().unwrap_or(name);
        let alias = words.nth(1).unwrap_or(short);
        let full = format!("{}{name}", prefix.trim());
        imports.insert(alias.to_string(), full.trim_start_matches('\\').to_string());
    }
}

/// The parents a clause names, each with its namespace. A bare name with no `use` line is left as
/// written, which is how PHP's own types and aliases such as `Eloquent` are looked up.
fn full_names<'a>(
    clause: Node<'a>,
    source: &'a [u8],
    walk: &'a Walk,
) -> impl Iterator<Item = String> + 'a {
    named(clause).into_iter().map(move |child| {
        let written = text(child, source);
        if let Some(full) = written.strip_prefix('\\') {
            return full.to_string();
        }
        let (first, rest) = written.split_at(written.find('\\').unwrap_or(written.len()));
        match walk.imports.get(first) {
            Some(full) => format!("{full}{rest}"),
            None if rest.is_empty() => written.into_owned(),
            None => in_namespace(&walk.namespace, &written),
        }
    })
}

fn in_namespace(namespace: &str, name: &str) -> String {
    format!("{namespace}\\{name}")
        .trim_start_matches('\\')
        .to_string()
}

fn class(node: Node, source: &[u8], walk: &Walk) -> DeclaredClass {
    let name = node.child_by_field_name("name");
    let mut class = DeclaredClass {
        name: name.map_or_else(String::new, |name| text(name, source).into_owned()),
        full_name: name.map_or_else(String::new, |name| {
            in_namespace(&walk.namespace, &text(name, source))
        }),
        is_trait: node.kind() == "trait_declaration",
        ..DeclaredClass::default()
    };
    let body = node.child_by_field_name("body");
    let traits = body.into_iter().flat_map(children);
    for clause in children(node).into_iter().chain(traits) {
        match clause.kind() {
            "base_clause" => {
                class.qualified.extend(full_names(clause, source, walk));
                class.extends.extend(short_names(clause, source));
                class.parents.extend(short_names(clause, source));
            }
            "use_declaration" => {
                class.qualified.extend(full_names(clause, source, walk));
                class.parents.extend(short_names(clause, source));
            }
            "class_interface_clause" => {
                class.qualified.extend(full_names(clause, source, walk));
                class.parents.extend(short_names(clause, source));
                class.contracts.extend(short_names(clause, source));
            }
            _ => {}
        }
    }
    class
}

fn visit(node: Node, inside: Option<usize>, source: &[u8], walk: &mut Walk) {
    let mut inside = inside;
    let field = |name| node.child_by_field_name(name);
    match node.kind() {
        kind if CLASSES.contains(&kind) => {
            inside = Some(walk.found.classes.len());
            let declared = class(node, source, walk);
            walk.found.classes.push(declared);
        }
        "namespace_definition" => {
            walk.namespace =
                field("name").map_or_else(String::new, |name| text(name, source).into());
        }
        "namespace_use_declaration" => import(&text(node, source), &mut walk.imports),
        "method_declaration" => declare(node, inside, source, walk),
        "function_definition" => declare(node, None, source, walk),
        "property_element" | "property_promotion_parameter" => {
            if let (Some(name), Some(class)) = (field("name"), inside) {
                let property = spelling(&text(name, source));
                walk.found.classes[class].properties.push(property);
            }
        }
        "member_call_expression" | "nullsafe_member_call_expression" | "scoped_call_expression" => {
            walk.dynamic |= field("name").is_some_and(|name| name.kind() != "name");
        }
        "function_call_expression" => {
            walk.dynamic |= field("function")
                .is_some_and(|name| DYNAMIC_FUNCTIONS.contains(&&*text(name, source)));
        }
        "array_creation_expression" => {
            walk.dynamic |= source[node.byte_range()].starts_with(b"[$this, $");
        }
        "string" | "encapsed_string" => {
            walk.found
                .strings
                .extend(leading_words(&text(node, source)));
            walk.found.prefixes.extend(interpolated_after(node, source));
        }
        "binary_expression" => {
            walk.found.prefixes.extend(joined_after(node, source));
        }
        _ => {}
    }
    for child in children(node) {
        visit(child, inside, source, walk);
    }
}

/// The names a quoted string starts with, one for each `|` part: `'export'`, `'max:4|unique_slug'`.
fn leading_words(quoted: &str) -> impl Iterator<Item = String> {
    let inner = quoted.get(1..quoted.len().saturating_sub(1)).unwrap_or("");
    inner.split('|').filter_map(|part| {
        let word = part.split([':', '.']).next()?;
        identifier(word).then(|| word.to_string())
    })
}

/// The start of a built name, without the namespace: `version_` in `'\Schema\version_'.$number`.
fn prefix(literal: &str) -> Option<String> {
    let word = literal.rsplit('\\').next()?;
    (word.len() >= SHORTEST_PREFIX && identifier(word)).then(|| word.to_string())
}

fn identifier(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_alphabetic())
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

/// `replace` in `"replace{$rule}"`.
fn interpolated_after(string: Node, source: &[u8]) -> Option<String> {
    let parts = children(string);
    let (first, rest) = parts.split_first()?;
    let word = text(*first, source);
    let joined = first.kind() == "string_content" && !rest.is_empty();
    prefix(&word).filter(|_| joined)
}

/// `render` in `'render'.$kind`.
fn joined_after(expression: Node, source: &[u8]) -> Option<String> {
    let dot = expression.child_by_field_name("operator")?.kind() == ".";
    let mut left = expression.child_by_field_name("left")?;
    // `'a'.$b.'version_'.$c` nests to the left, so the literal before `$c` is further down.
    if left.kind() == "binary_expression" {
        left = left.child_by_field_name("right")?;
    }
    if !dot || !matches!(left.kind(), "string" | "encapsed_string") {
        return None;
    }
    let quoted = text(left, source);
    let word = quoted.get(1..quoted.len().checked_sub(1)?)?;
    prefix(word)
}

fn declare(node: Node, inside: Option<usize>, source: &[u8], walk: &mut Walk) {
    let (Some(name), Some(_)) = (
        node.child_by_field_name("name"),
        node.child_by_field_name("body"),
    ) else {
        return;
    };
    let name = text(name, source).into_owned();
    let returns_accessor = node
        .child_by_field_name("return_type")
        .is_some_and(|kind| text(kind, source).contains("Attribute"));
    let excused = name.starts_with("__")
        || node.child_by_field_name("attributes").is_some()
        || returns_accessor
        || inside.is_some_and(|class| called_by_the_framework(&name, &walk.found.classes[class]));
    if excused {
        return;
    }
    let visibility = children(node)
        .into_iter()
        .find(|child| child.kind() == "visibility_modifier")
        .map(|child| text(child, source));
    walk.found.functions.push(Declared {
        class: inside,
        lines: (node.start_position().row + 1, node.end_position().row + 1),
        private: visibility.as_deref() == Some("private"),
        protected: visibility.as_deref() == Some("protected"),
        outside_hook: matches!(name.as_str(), "boot" | "initialize")
            || OUTSIDE_HOOKS
                .iter()
                .any(|prefix| after(&name, prefix).is_some()),
        accesses: inside.and_then(|_| {
            ["get", "set", "is", "has", "with"]
                .iter()
                .find_map(|prefix| after(&name, prefix))
                .map(spelling)
        }),
        name,
    });
}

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
/// Calls that list the files in a folder. `in` and `discover*` are Symfony's Finder and Filament.
const FOLDER_LISTINGS: [&str; 7] = [
    "allFiles",
    "directories",
    "files",
    "glob",
    "in",
    "RecursiveDirectoryIterator",
    "scandir",
];
/// Laravel's helpers for a path, and the folder each starts in.
const PATH_HELPERS: [(&str, &str); 2] = [("app_path", ""), ("base_path", "")];
const DYNAMIC_FUNCTIONS: [&str; 3] = ["method_exists", "call_user_func", "call_user_func_array"];

pub(super) const LOOKS_FOR: [&str; 4] = [
    "registerForAutoconfiguration",
    "is_subclass_of",
    "isSubclassOf",
    "implementsInterface",
];

/// `get`, `set` and `is` would hide every accessor, so shorter prefixes than this are ignored.
const SHORTEST_PREFIX: usize = 4;

#[derive(Default)]
struct Walk<'a> {
    folder: &'a str,
    found: Declarations,
    dynamic: bool,
    variable_call: bool,
    lists_folders: bool,
    /// Folders the file names, which count only if it lists folders.
    named: Vec<String>,
    /// What the file's `use` lines make each short name stand for.
    imports: HashMap<String, String>,
    namespace: String,
}

pub fn declarations(path: &str, root: Node, source: &[u8]) -> Declarations {
    let mut walk = Walk {
        folder: path.rsplit_once('/').map_or("", |split| split.0),
        ..Walk::default()
    };
    visit(root, None, source, &mut walk);
    let mut found = walk.found;
    if walk.lists_folders {
        found.searched.extend(walk.named);
    }
    if loaded_by_folder(path) {
        found.functions.clear();
    }
    if loaded_by_folder(path) || found_by_path(path) {
        found
            .classes
            .iter_mut()
            .for_each(|class| class.listable = None);
    }
    found.dynamic = walk.dynamic || walk.variable_call;
    if walk.dynamic {
        found.functions.retain(|function| function.class.is_none());
    } else {
        found.prefixes.clear();
    }
    found
}

/// The methods a configuration file names without writing them: `event: kernel.response` is
/// `onKernelResponse`.
pub fn named_in_config(path: &str, text: &str) -> Vec<String> {
    if !path.ends_with(".yaml") && !path.ends_with(".yml") {
        return Vec::new();
    }
    text.split("event:")
        .skip(1)
        .filter_map(|rest| {
            let event = rest
                .trim_start_matches([' ', '\'', '"'])
                .split(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '_')))
                .next()?;
            let words = event.split(['.', '_']).filter(|word| !word.is_empty());
            let name: String = words
                .flat_map(|word| {
                    let (first, rest) = word.split_at(1);
                    [first.to_uppercase(), rest.to_string()]
                })
                .collect();
            (!name.is_empty()).then(|| format!("on{name}"))
        })
        .collect()
}

/// Composer takes a package with no `type` to be a library, and only a named one can be published.
pub fn is_library(manifest: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(manifest).is_ok_and(|manifest| {
        manifest["type"] == "library" || manifest["type"].is_null() && manifest["name"].is_string()
    })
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

/// Test runners, Laravel's policy discovery and IDEs find these by where they are or what they are
/// called.
fn found_by_path(path: &str) -> bool {
    let path = format!("/{}", path.to_lowercase());
    path.contains("/tests/") || path.contains("/policies/") || path.contains("/_ide_helper")
}

/// `$scheme_id` is the property behind `getSchemeId`.
fn spelling(name: &str) -> String {
    name.replace(['$', '_'], "").to_lowercase()
}

fn after<'a>(name: &'a str, prefix: &str) -> Option<&'a str> {
    name.strip_prefix(prefix)
        .filter(|rest| rest.starts_with(char::is_uppercase))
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
    named(clause)
        .into_iter()
        .map(move |child| full_name(&text(child, source), walk))
}

fn full_name(written: &str, walk: &Walk) -> String {
    if let Some(full) = written.strip_prefix('\\') {
        return full.to_string();
    }
    let (first, rest) = written.split_at(written.find('\\').unwrap_or(written.len()));
    match walk.imports.get(first) {
        Some(full) => format!("{full}{rest}"),
        None if rest.is_empty() => written.to_string(),
        None => in_namespace(&walk.namespace, written),
    }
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
        attributed: node.child_by_field_name("attributes").is_some(),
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
    class.listable = listable(node, source);
    class
}

/// An attribute usually registers a class with something that then finds it, such as a route.
fn listable(node: Node, source: &[u8]) -> Option<(&'static str, (usize, usize))> {
    let kind = match node.kind() {
        "class_declaration" => "class",
        "trait_declaration" => "trait",
        "interface_declaration" => "interface",
        "enum_declaration" => "enum",
        _ => return None,
    };
    let marked = |node: Node| node.child_by_field_name("attributes").is_some();
    let body = node.child_by_field_name("body");
    let policy = node
        .child_by_field_name("name")
        .is_some_and(|name| text(name, source).ends_with("Policy"));
    if policy || marked(node) || body.into_iter().flat_map(children).any(marked) {
        return None;
    }
    let lines = (node.start_position().row + 1, node.end_position().row + 1);
    Some((kind, lines))
}

/// `models/labels` from `'App\\Models\\Labels\\'`. The first part is left off, because `App` is often
/// `src`, and a root namespace alone would cover everything.
fn namespace_folder(literal: &str) -> Option<String> {
    let literal = literal.replace("\\\\", "\\");
    let (namespace, _) = literal.trim_start_matches('\\').rsplit_once('\\')?;
    let (_, folder) = namespace.split_once('\\')?;
    Some(folder.replace('\\', "/").to_lowercase())
}

/// The namespace in a `sprintf` format such as `'App\\Maps\\%sMap'`.
fn format_folder(literal: &str) -> Option<String> {
    let (start, _) = literal.split_once("%s")?;
    namespace_folder(start)
}

/// What a double-quoted string says before the first variable in it.
fn before_the_variable(string: Node, source: &[u8]) -> Option<String> {
    let variable = children(string)
        .into_iter()
        .find(|part| !matches!(part.kind(), "string_content" | "escape_sequence"))?;
    let start = &source[string.start_byte() + 1..variable.start_byte()];
    Some(String::from_utf8_lossy(start).into_owned())
}

/// The folder a path such as `/Preferences/*.php` names under `base`. A file names none.
fn folder_of(base: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.split('/').filter(|part| !part.is_empty()).collect();
    let mut wild = false;
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part if part.contains(['*', '{']) => {
                wild = true;
                break;
            }
            part => parts.push(part),
        }
    }
    let file = !wild
        && path
            .rsplit('/')
            .next()
            .is_some_and(|last| last.contains('.') && last != "..");
    (!file && !parts.is_empty()).then(|| parts.join("/").to_lowercase())
}

fn unquoted(literal: &str) -> &str {
    literal
        .get(1..literal.len().saturating_sub(1))
        .unwrap_or("")
}

/// Records folders named by `__DIR__`, `app_path()` or a path handed to a call that lists folders.
fn folders(node: Node, source: &[u8], walk: &mut Walk) {
    let quoted = |node: &Node| matches!(node.kind(), "string" | "encapsed_string");
    match node.kind() {
        "name" if text(node, source) == "__DIR__" => {
            let joined = node.parent().filter(|parent| {
                parent.kind() == "binary_expression"
                    && parent.child_by_field_name("left") == Some(node)
            });
            let path = joined
                .and_then(|parent| parent.child_by_field_name("right"))
                .filter(quoted);
            let path = path.map_or_else(String::new, |path| unquoted(&text(path, source)).into());
            walk.named.extend(folder_of(walk.folder, &path));
        }
        "function_call_expression"
        | "member_call_expression"
        | "scoped_call_expression"
        | "object_creation_expression" => {
            let called = node
                .child_by_field_name("function")
                .or_else(|| node.child_by_field_name("name"))
                .or_else(|| {
                    children(node)
                        .into_iter()
                        .find(|child| child.kind() == "name")
                });
            let Some(called) = called.map(|called| text(called, source)) else {
                return;
            };
            let lists = FOLDER_LISTINGS.contains(&&*called) || called.starts_with("discover");
            walk.lists_folders |= lists;
            let base = PATH_HELPERS.iter().find(|helper| helper.0 == called);
            if !lists && base.is_none() {
                return;
            }
            let arguments = node.child_by_field_name("arguments").or_else(|| {
                children(node)
                    .into_iter()
                    .find(|child| child.kind() == "arguments")
            });
            for argument in arguments.into_iter().flat_map(children).flat_map(children) {
                if quoted(&argument) {
                    let path = text(argument, source);
                    let base = base.map_or("", |helper| helper.1);
                    walk.named.extend(folder_of(base, unquoted(&path)));
                }
            }
        }
        _ => {}
    }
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
        "method_declaration" => {
            let private = children(node).into_iter().any(|child| {
                child.kind() == "visibility_modifier" && text(child, source) == "private"
            });
            let overridable =
                !private || inside.is_some_and(|class| walk.found.classes[class].is_trait);
            if let (Some(class), Some(name), true) = (inside, field("name"), overridable) {
                walk.found.classes[class]
                    .methods
                    .push(text(name, source).into_owned());
            }
            declare(node, inside, source, walk);
        }
        "function_definition" => declare(node, None, source, walk),
        "property_element" | "property_promotion_parameter" => {
            if let (Some(name), Some(class)) = (field("name"), inside) {
                let property = spelling(&text(name, source));
                walk.found.classes[class].properties.push(property);
            }
        }
        "member_call_expression" | "nullsafe_member_call_expression" | "scoped_call_expression" => {
            looks_for(node, source, walk);
            asks_for(node, source, walk);
            walk.dynamic |= field("name").is_some_and(|name| name.kind() != "name");
            // laravel/ui names the controllers in this folder from inside the dependency.
            if source[node.byte_range()].starts_with(b"Auth::routes(") {
                walk.found.searched.push("controllers/auth".to_string());
            }
        }
        "function_call_expression" => {
            looks_for(node, source, walk);
            asks_for(node, source, walk);
            sprintf_pieces(node, source, walk);
            walk.dynamic |= field("function")
                .is_some_and(|name| DYNAMIC_FUNCTIONS.contains(&&*text(name, source)));
            walk.variable_call |=
                field("function").is_some_and(|name| name.kind() == "variable_name");
        }
        "array_creation_expression" => {
            if let [object, name] = children(node)
                .into_iter()
                .filter_map(|element| element.named_child(0))
                .collect::<Vec<_>>()[..]
                && text(object, source).starts_with('$')
                && let Some(name) = literal(name, source)
            {
                walk.found.called.push(name);
            }
            walk.dynamic |= source[node.byte_range()].starts_with(b"[$this, $");
        }
        "string" | "encapsed_string" => {
            interpolated_pieces(node, source, walk);
            walk.found
                .strings
                .extend(leading_words(&text(node, source)));
            walk.found.prefixes.extend(interpolated_after(node, source));
            walk.found
                .searched
                .extend(format_folder(unquoted(&text(node, source))));
            walk.found.searched.extend(
                before_the_variable(node, source).and_then(|start| namespace_folder(&start)),
            );
        }
        "binary_expression" => {
            dotted_pieces(node, source, walk);
            walk.found.prefixes.extend(joined_after(node, source));
            walk.found
                .searched
                .extend(joined_literal(node, source).and_then(|word| namespace_folder(&word)));
        }
        _ => {}
    }
    folders(node, source, walk);
    for child in children(node) {
        visit(child, inside, source, walk);
    }
}

fn word(literal: &str) -> Option<String> {
    let word = literal.rsplit('\\').next()?;
    let plain = word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    (plain && !word.is_empty()).then(|| word.to_string())
}

/// Keeps what was built around the middle of a name: `Proxy` from `$model.'Proxy'`, and `on` with
/// `Saved` from `'on'.$event.'Saved'`.
fn keep_pieces(start: Option<String>, end: Option<String>, walk: &mut Walk) {
    match (start, end) {
        (Some(start), Some(end)) => walk.found.pairs.push((start, end)),
        (None, Some(end)) => walk.found.endings.push(end),
        _ => {}
    }
}

fn dotted_pieces(expression: Node, source: &[u8], walk: &mut Walk) {
    let dotted = |node: Node| {
        node.kind() == "binary_expression"
            && node
                .child_by_field_name("operator")
                .is_some_and(|operator| operator.kind() == ".")
    };
    if !dotted(expression) || expression.parent().is_some_and(dotted) {
        return;
    }
    let mut operands = Vec::new();
    let mut node = expression;
    while dotted(node) {
        operands.extend(node.child_by_field_name("right"));
        let Some(left) = node.child_by_field_name("left") else {
            return;
        };
        node = left;
    }
    operands.push(node);
    operands.reverse();
    let literal = |node: &Node| {
        let quoted = matches!(node.kind(), "string" | "encapsed_string");
        quoted
            .then(|| word(unquoted(&text(*node, source))))
            .flatten()
    };
    let (first, last) = (
        operands.first().and_then(literal),
        operands.last().and_then(literal),
    );
    let inside = &operands[1..operands.len() - 1];
    let built = operands.len() > 2 && inside.iter().any(|node| literal(node).is_none())
        || operands.len() == 2 && (first.is_none() || last.is_none());
    if built {
        keep_pieces(first, last, walk);
    }
}

fn interpolated_pieces(string: Node, source: &[u8], walk: &mut Walk) {
    let parts = children(string);
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
        return;
    };
    if parts.len() < 2 || parts.iter().all(|part| part.kind() == "string_content") {
        return;
    }
    let content = |part: &Node| {
        (part.kind() == "string_content")
            .then(|| word(&text(*part, source)))
            .flatten()
    };
    keep_pieces(content(first), content(last), walk);
}

fn sprintf_pieces(call: Node, source: &[u8], walk: &mut Walk) {
    let is_sprintf = call
        .child_by_field_name("function")
        .is_some_and(|name| text(name, source).eq_ignore_ascii_case("sprintf"));
    let format = call
        .child_by_field_name("arguments")
        .and_then(|arguments| arguments.named_child(0))
        .and_then(|argument| argument.named_child(0))
        .filter(|format| format.kind() == "string");
    if let (true, Some(format)) = (is_sprintf, format)
        && let Some((start, end)) = unquoted(&text(format, source)).split_once("%s")
    {
        keep_pieces(word(start), word(end), walk);
    }
}

/// The method named by `method_exists($this, 'afterSave')` or `$this->callHook('afterSave')`.
fn asks_for(call: Node, source: &[u8], walk: &mut Walk) {
    let name = call
        .child_by_field_name("name")
        .or_else(|| call.child_by_field_name("function"));
    let Some(name) = name.map(|name| text(name, source).to_ascii_lowercase()) else {
        return;
    };
    let arguments: Vec<Node> = call
        .child_by_field_name("arguments")
        .map(children)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|argument| argument.named_child(0))
        .collect();
    let asked = if matches!(name.as_str(), "method_exists" | "is_callable") {
        arguments.last()
    } else if name.starts_with("call") && name.contains("hook") {
        arguments.first()
    } else {
        None
    };
    walk.found
        .called
        .extend(asked.and_then(|argument| literal(*argument, source)));
}

/// What a plain quoted string says, if it is a name.
fn literal(node: Node, source: &[u8]) -> Option<String> {
    let quoted = matches!(node.kind(), "string" | "encapsed_string");
    let inner = unquoted(&text(node, source)).to_string();
    (quoted && inner.chars().all(|c| c.is_alphanumeric() || c == '_') && !inner.is_empty())
        .then_some(inner)
}

/// The classes named in `registerForAutoconfiguration(Plugin::class)`: what is built on them is found
/// by something that never names it.
fn looks_for(call: Node, source: &[u8], walk: &mut Walk) {
    let name = call
        .child_by_field_name("name")
        .or_else(|| call.child_by_field_name("function"));
    let looks = name.is_some_and(|name| LOOKS_FOR.contains(&&*text(name, source)));
    if let (true, Some(arguments)) = (looks, call.child_by_field_name("arguments")) {
        classes_named(arguments, source, walk);
    }
}

fn classes_named(node: Node, source: &[u8], walk: &mut Walk) {
    if node.kind() == "class_constant_access_expression"
        && node
            .child(2)
            .is_some_and(|name| text(name, source) == "class")
        && let Some(class) = node.child(0)
    {
        let written = text(class, source);
        let mut full = full_name(&written, walk);
        // `Plugin::class` with no `use` line means the namespace's own, unlike a parent.
        if full == written {
            full = in_namespace(&walk.namespace, &written);
        }
        walk.found.registered.push(full);
    }
    for child in children(node) {
        classes_named(child, source, walk);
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
    prefix(&joined_literal(expression, source)?)
}

/// What the quoted string says that something is put on the end of.
fn joined_literal(expression: Node, source: &[u8]) -> Option<String> {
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
    quoted
        .get(1..quoted.len().checked_sub(1)?)
        .map(str::to_string)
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
    let annotated = node
        .prev_sibling()
        .filter(|comment| comment.kind() == "comment")
        .is_some_and(|comment| {
            let doc = text(comment, source);
            doc.starts_with("/**")
                && doc
                    .split('@')
                    .skip(1)
                    .any(|tag| tag.starts_with(char::is_uppercase))
        });
    let excused = name.starts_with("__")
        || annotated
        || node.child_by_field_name("attributes").is_some()
        || returns_accessor;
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
        accesses: inside.and_then(|_| {
            ["get", "set", "is", "has", "with"]
                .iter()
                .find_map(|prefix| after(&name, prefix))
                .map(spelling)
        }),
        name,
        exported: false,
    });
}

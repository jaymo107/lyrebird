//! What `unused` reads from TypeScript and JavaScript: what a file exports, what it imports, and
//! whether a `package.json` is for a package others install.

use super::Declared;
use tree_sitter::Node;

const DECLARATIONS: [&str; 8] = [
    "function_declaration",
    "generator_function_declaration",
    "class_declaration",
    "abstract_class_declaration",
    "lexical_declaration",
    "interface_declaration",
    "type_alias_declaration",
    "enum_declaration",
];
const FUNCTIONS: [&str; 3] = [
    "arrow_function",
    "function_expression",
    "generator_function",
];
const PUBLISHING_FIELDS: [&str; 4] = ["exports", "module", "types", "typings"];

/// Marks a specifier whose namespace import is read as a whole, so any of its names may be used.
pub const WHOLE: char = '*';

/// Marks an `export * from` source: whatever reads the file as a whole reads that module too.
pub const FORWARD: char = '>';

pub fn exported(root: Node, source: &[u8]) -> Vec<Declared> {
    let mut found = Vec::new();
    let mut cursor = root.walk();
    for statement in root.children(&mut cursor) {
        let Some(declaration) = plain_export(statement) else {
            continue;
        };
        let lines = (
            statement.start_position().row + 1,
            statement.end_position().row + 1,
        );
        let Some(name) = declared_name(declaration, source) else {
            continue;
        };
        found.push(Declared {
            name,
            class: None,
            lines,
            private: false,
            protected: false,
            accesses: None,
            exported: true,
        });
    }
    found
}

/// The declaration of `export function f() {}` and its kind, but not of `export default`, a
/// re-export, `export { a }`, or a class with a decorator, which registers it.
fn plain_export(statement: Node) -> Option<Node> {
    if statement.kind() != "export_statement" || statement.child_by_field_name("source").is_some() {
        return None;
    }
    let mut cursor = statement.walk();
    let is_default = statement
        .children(&mut cursor)
        .any(|child| child.kind() == "default");
    let declaration = statement.child_by_field_name("declaration")?;
    let mut inner = declaration.walk();
    let decorated = is_decorated(statement, &mut cursor) || is_decorated(declaration, &mut inner);
    (!is_default && !decorated && DECLARATIONS.contains(&declaration.kind())).then_some(declaration)
}

fn is_decorated<'a>(node: Node<'a>, cursor: &mut tree_sitter::TreeCursor<'a>) -> bool {
    node.children(cursor)
        .any(|child| child.kind() == "decorator")
}

/// The one name a declaration gives. A constant is listed only when it is a function: what else
/// reads the module may collect a value, as an ORM does its tables. `export const a = 1, b = 2`
/// shares its lines, so it is left alone, and so is a destructuring.
fn declared_name(declaration: Node, source: &[u8]) -> Option<String> {
    let mut cursor = declaration.walk();
    let mut declarators = declaration
        .children(&mut cursor)
        .filter(|child| child.kind() == "variable_declarator");
    let named = match declaration.kind() {
        "lexical_declaration" => declarators
            .next()
            .filter(|_| declarators.next().is_none())
            .filter(|only| {
                let value = only.child_by_field_name("value");
                value.is_some_and(|value| FUNCTIONS.contains(&value.kind()))
            }),
        _ => Some(declaration),
    };
    let name = named?.child_by_field_name("name")?;
    matches!(name.kind(), "identifier" | "type_identifier")
        .then(|| String::from_utf8_lossy(&source[name.byte_range()]).into_owned())
}

/// Every module this file imports, re-exports, requires or `import()`s, as written. A namespace
/// import or loaded module that is used other than as `name.member` is written again with `WHOLE`
/// in front, and an `export * from` with `FORWARD`.
pub fn sources(root: Node, source: &[u8]) -> Vec<String> {
    let text = |node: Node| String::from_utf8_lossy(&source[node.byte_range()]).into_owned();
    let mut found = Vec::new();
    let mut todo = vec![root];
    while let Some(node) = todo.pop() {
        let mut cursor = node.walk();
        todo.extend(node.children(&mut cursor));
        let specifier = match node.kind() {
            "import_statement" | "export_statement" => node.child_by_field_name("source"),
            "call_expression" => loaded_module(node, source),
            _ => None,
        };
        let Some(specifier) = specifier.map(|node| unquoted(&text(node))) else {
            continue;
        };
        let whole = match node.kind() {
            "import_statement" => {
                namespace(node).is_some_and(|name| escapes(root, node, &text(name), source))
            }
            "call_expression" => reads_whole(node, root, source),
            _ => false,
        };
        if whole {
            found.push(format!("{WHOLE}{specifier}"));
        }
        if node.kind() == "export_statement" && is_star(node) {
            found.push(format!("{FORWARD}{specifier}"));
        }
        found.push(specifier);
    }
    found
}

fn unquoted(literal: &str) -> String {
    let inside = literal.get(1..literal.len().saturating_sub(1));
    inside.unwrap_or_default().to_string()
}

/// The string in `require('x')` and `import('x')`.
fn loaded_module<'a>(call: Node<'a>, source: &[u8]) -> Option<Node<'a>> {
    let function = call.child_by_field_name("function")?;
    let loads = function.kind() == "import" || &source[function.byte_range()] == b"require";
    let mut cursor = call.walk();
    let arguments: Vec<Node> = call
        .child_by_field_name("arguments")?
        .named_children(&mut cursor)
        .collect();
    match (loads, arguments.as_slice()) {
        (true, [only]) if only.kind() == "string" => Some(*only),
        _ => None,
    }
}

/// `export * from './x'`, but not `export * as x from './x'` or `export { a } from './x'`.
fn is_star(export: Node) -> bool {
    let mut cursor = export.walk();
    export
        .children(&mut cursor)
        .any(|child| child.kind() == "*")
}

/// Whether what `require('x')` or `import('x')` gives is used other than to reach one member:
/// passed on, indexed by a key, or held in a name that is. Destructuring names its members, and
/// `() => import('./Page')` and `return import('./Page')` load a page for whatever calls them.
fn reads_whole(call: Node, root: Node, source: &[u8]) -> bool {
    let value = match call.parent() {
        Some(parent) if parent.kind() == "await_expression" => parent,
        _ => call,
    };
    let Some(parent) = value.parent() else {
        return false;
    };
    match parent.kind() {
        "expression_statement" | "member_expression" | "arrow_function" | "return_statement" => {
            false
        }
        "variable_declarator" => {
            let Some(name) = parent.child_by_field_name("name") else {
                return false;
            };
            let name_text = String::from_utf8_lossy(&source[name.byte_range()]);
            name.kind() == "identifier" && escapes(root, parent, &name_text, source)
        }
        _ => true,
    }
}

/// `icons` in `import * as icons from './icons'`.
fn namespace(import: Node) -> Option<Node> {
    let mut cursor = import.walk();
    let clause = import
        .children(&mut cursor)
        .find(|child| child.kind() == "import_clause")?;
    let mut inner = clause.walk();
    let star = clause
        .children(&mut inner)
        .find(|child| child.kind() == "namespace_import")?;
    let mut last = star.walk();
    star.children(&mut last)
        .find(|child| child.kind() == "identifier")
}

/// Whether `name` is used in the file other than to reach one member, as `name.member` does.
fn escapes(root: Node, binding: Node, name: &str, source: &[u8]) -> bool {
    let mut todo = vec![root];
    while let Some(node) = todo.pop() {
        if node.id() == binding.id() {
            continue;
        }
        let mut cursor = node.walk();
        todo.extend(node.children(&mut cursor));
        let is_name = matches!(node.kind(), "identifier" | "shorthand_property_identifier")
            && &source[node.byte_range()] == name.as_bytes();
        if is_name && !reaches_member(node) {
            return true;
        }
    }
    false
}

fn reaches_member(name: Node) -> bool {
    let Some(parent) = name.parent() else {
        return false;
    };
    match parent.kind() {
        "member_expression" => parent.child_by_field_name("object") == Some(name),
        "nested_type_identifier" | "nested_identifier" => {
            parent.child_by_field_name("module") == Some(name)
        }
        _ => false,
    }
}

/// Whether a `package.json` is for something others install: it says what to load or what its
/// types are. `main` alone counts unless the package is private.
pub fn is_published(manifest: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(manifest).is_ok_and(|manifest| {
        PUBLISHING_FIELDS
            .iter()
            .any(|field| !manifest[field].is_null())
            || manifest["private"] != true && !manifest["main"].is_null()
    })
}

#[cfg(test)]
mod tests {
    use super::is_published;

    #[test]
    fn a_package_is_published_when_it_says_what_others_load() {
        for (manifest, published) in [
            (r#"{"exports": "./a.js"}"#, true),
            (r#"{"module": "./a.js"}"#, true),
            (r#"{"types": "./a.d.ts"}"#, true),
            (r#"{"typings": "./a.d.ts", "private": true}"#, true),
            (r#"{"exports": "./a.js", "private": true}"#, true),
            (r#"{"main": "./a.js"}"#, true),
            (r#"{"main": "./a.js", "private": true}"#, false),
            (r#"{"bin": "./cli.js"}"#, false),
            ("{}", false),
            ("not json", false),
        ] {
            assert_eq!(is_published(manifest.as_bytes()), published, "{manifest}");
        }
    }
}

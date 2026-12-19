//! What a class holds, and what decides whether a method can move into a trait.

pub mod unused;
pub mod vendor;

use crate::unit::{Class, Method, fold};
use std::collections::HashMap;
use tree_sitter::Node;

const RELATIONS: [&str; 11] = [
    "belongsTo",
    "belongsToMany",
    "hasMany",
    "hasManyThrough",
    "hasOne",
    "hasOneThrough",
    "morphMany",
    "morphOne",
    "morphTo",
    "morphToMany",
    "morphedByMany",
];
const RELATION_TYPES: [&str; 12] = [
    "BelongsTo",
    "BelongsToMany",
    "HasMany",
    "HasManyThrough",
    "HasOne",
    "HasOneOrMany",
    "HasOneThrough",
    "MorphMany",
    "MorphOne",
    "MorphTo",
    "MorphToMany",
    "Relation",
];

#[derive(Default)]
struct Scope {
    namespace: String,
    imports: HashMap<String, String>,
}

impl Scope {
    fn resolve(&self, written: &str) -> String {
        if let Some(full) = written.strip_prefix('\\') {
            return full.to_string();
        }
        let (first, rest) = written.split_at(written.find('\\').unwrap_or(written.len()));
        match self.imports.get(first) {
            Some(full) => format!("{full}{rest}"),
            None if self.namespace.is_empty() => written.to_string(),
            None => format!("{}\\{written}", self.namespace),
        }
    }

    fn import(&mut self, statement: &str) {
        let list = statement
            .trim_start_matches("use")
            .trim_end_matches(';')
            .trim();
        if list.starts_with("function ") || list.starts_with("const ") {
            return;
        }
        let (prefix, names) = match list.split_once('{') {
            Some((prefix, names)) => (prefix.trim(), names.trim_end_matches('}')),
            None => ("", list),
        };
        for name in names.split(',') {
            let mut words = name.split_whitespace();
            let Some(path) = words.next() else {
                continue;
            };
            let full = format!("{prefix}{path}")
                .trim_start_matches('\\')
                .to_string();
            let short = words.nth(1).unwrap_or_else(|| last(&full)).to_string();
            self.imports.insert(short, full);
        }
    }
}

fn last(name: &str) -> &str {
    name.rsplit('\\').next().unwrap_or(name)
}

fn text<'a>(node: Node, source: &'a [u8]) -> &'a str {
    node.utf8_text(source).unwrap_or_default()
}

fn children(node: Node) -> Vec<Node> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

fn names(node: Node, source: &[u8], scope: &Scope) -> Vec<String> {
    children(node)
        .into_iter()
        .filter(|child| matches!(child.kind(), "name" | "qualified_name"))
        .map(|child| scope.resolve(text(child, source)))
        .collect()
}

pub fn classes(root: Node, source: &[u8]) -> Vec<Class> {
    let mut found = Vec::new();
    declarations(root, source, &mut Scope::default(), &mut found);
    found
}

fn declarations(node: Node, source: &[u8], scope: &mut Scope, found: &mut Vec<Class>) {
    for child in children(node) {
        match child.kind() {
            "namespace_definition" => {
                let name = child.child_by_field_name("name");
                *scope = Scope {
                    namespace: name.map_or_else(String::new, |n| text(n, source).to_string()),
                    ..Scope::default()
                };
                declarations(child, source, scope, found);
            }
            "namespace_use_declaration" => scope.import(text(child, source)),
            "class_declaration" | "trait_declaration" | "enum_declaration" => {
                found.extend(class(child, source, scope))
            }
            _ => declarations(child, source, scope, found),
        }
    }
}

fn class(node: Node, source: &[u8], scope: &Scope) -> Option<Class> {
    let name = text(node.child_by_field_name("name")?, source);
    let mut class = Class {
        file: 0,
        name: match scope.namespace.is_empty() {
            true => name.to_string(),
            false => format!("{}\\{name}", scope.namespace),
        },
        extends: None,
        uses: Vec::new(),
        methods: Vec::new(),
    };
    for child in children(node) {
        if child.kind() == "base_clause" {
            class.extends = names(child, source, scope).pop();
        }
    }
    for member in children(node.child_by_field_name("body")?) {
        match member.kind() {
            "use_declaration" => class.uses.extend(names(member, source, scope)),
            "method_declaration" => class.methods.extend(method(member, source, scope)),
            _ => {}
        }
    }
    Some(class)
}

#[derive(Default)]
struct Facts {
    tokens: Vec<u64>,
    refers_to: Vec<String>,
    calls_on_this: Vec<String>,
    relation: bool,
}

fn method(node: Node, source: &[u8], scope: &Scope) -> Option<Method> {
    let name = text(node.child_by_field_name("name")?, source);
    let mut facts = Facts::default();
    read(node, source, scope, &mut facts);
    let returned = node.child_by_field_name("return_type");
    facts.relation |= returned.is_some_and(|kind| {
        text(kind, source)
            .split(['|', '&', '?', '\\'])
            .any(|part| RELATION_TYPES.contains(&part.trim()))
    });
    // Public is the default, so writing it or not is the same method.
    let mut modifiers: Vec<&str> = children(node)
        .into_iter()
        .filter(|child| child.kind().ends_with("_modifier") && child.kind() != "reference_modifier")
        .map(|child| text(child, source))
        .filter(|word| *word != "public")
        .collect();
    modifiers.sort_unstable();
    let body = node.child_by_field_name("body");
    let empty = body.is_none_or(|body| children(body).iter().all(|c| c.kind() == "comment"));
    let movable = !empty && !name.eq_ignore_ascii_case("__construct");
    facts.refers_to.sort_unstable();
    facts.refers_to.dedup();
    Some(Method {
        name: name.to_string(),
        lines: (node.start_position().row + 1, node.end_position().row + 1),
        bytes: (node.start_byte(), node.end_byte()),
        identity: movable.then(|| fold(0, facts.tokens)),
        modifiers: modifiers.join(" "),
        refers_to: facts.refers_to,
        calls_on_this: facts.calls_on_this,
        relation: facts.relation,
    })
}

fn token(text: &str) -> u64 {
    fold(0xcbf29ce484222325, text.bytes().map(u64::from))
}

fn read(node: Node, source: &[u8], scope: &Scope, facts: &mut Facts) {
    let kind = node.kind();
    if kind == "comment" || kind.ends_with("_modifier") && kind != "reference_modifier" {
        return;
    }
    note(node, source, scope, facts);
    let whole = matches!(kind, "string" | "encapsed_string" | "heredoc" | "nowdoc");
    if node.child_count() == 0 || whole {
        facts.tokens.push(token(text(node, source)));
        if !whole {
            return;
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        match whole {
            // Its text is counted already; only look for class names and calls inside it.
            true => inside(child, source, scope, facts),
            false => read(child, source, scope, facts),
        }
    }
}

fn inside(node: Node, source: &[u8], scope: &Scope, facts: &mut Facts) {
    note(node, source, scope, facts);
    for child in children(node) {
        inside(child, source, scope, facts);
    }
}

fn note(node: Node, source: &[u8], scope: &Scope, facts: &mut Facts) {
    let class = match node.kind() {
        "named_type" | "attribute" | "object_creation_expression" => node.named_child(0),
        "class_constant_access_expression" => node.named_child(0),
        "scoped_call_expression" | "scoped_property_access_expression" => {
            node.child_by_field_name("scope")
        }
        "binary_expression" => node
            .child_by_field_name("operator")
            .filter(|operator| operator.kind() == "instanceof")
            .and_then(|_| node.child_by_field_name("right")),
        "member_call_expression" => {
            let called = node.child_by_field_name("name").map(|n| text(n, source));
            let object = node.child_by_field_name("object").map(|n| text(n, source));
            if let Some(called) = called {
                facts.relation |= RELATIONS.contains(&called);
                if object == Some("$this") {
                    facts.calls_on_this.push(called.to_string());
                }
            }
            None
        }
        _ => None,
    };
    let Some(class) = class.filter(|c| matches!(c.kind(), "name" | "qualified_name")) else {
        return;
    };
    let written = text(class, source);
    if !matches!(written, "self" | "static" | "parent") {
        facts.refers_to.push(scope.resolve(written));
    }
}

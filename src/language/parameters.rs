//! What `unused` needs to find a parameter every call fills the same way: the functions with their
//! parameters, and what every call passes in each position. Nothing here is specific to a language.

use super::{ChildOf, Language};
use std::collections::HashMap;
use tree_sitter::Node;

/// The longest value worth printing on a line.
const LONGEST_VALUE: usize = 40;

pub struct Parameter {
    pub name: String,
    pub default: bool,
}

pub struct Signature {
    pub name: String,
    pub lines: (usize, usize),
    /// `None` where a position cannot be checked, such as a destructured parameter.
    pub parameters: Vec<Option<Parameter>>,
}

/// What the calls of one name pass in one position.
#[derive(Default)]
pub struct Position {
    /// The calls that pass anything here.
    pub given: usize,
    /// The one fixed value every call that gave one passed.
    pub value: Option<String>,
    /// A call passed something else, or the calls passed different values.
    pub varies: bool,
}

#[derive(Default)]
pub struct Calls {
    pub count: usize,
    /// A call passed a spread, a named argument or a list this could not read.
    pub unreadable: bool,
    pub positions: Vec<Position>,
}

impl Calls {
    pub fn merge(&mut self, other: Calls) {
        self.count += other.count;
        self.unreadable |= other.unreadable;
        if self.positions.len() < other.positions.len() {
            self.positions
                .resize_with(other.positions.len(), Position::default);
        }
        for (mine, theirs) in self.positions.iter_mut().zip(other.positions) {
            mine.given += theirs.given;
            mine.varies |= theirs.varies;
            mine.add(theirs.value);
        }
    }
}

impl Position {
    fn add(&mut self, value: Option<String>) {
        match (&self.value, value) {
            (_, None) => {}
            (None, value) => self.value = value,
            (Some(known), Some(value)) if *known != value => self.varies = true,
            _ => {}
        }
    }
}

#[derive(Default)]
pub struct Seen {
    pub signatures: Vec<Signature>,
    /// Names declared with no body, which still claim the name.
    pub bodiless: Vec<String>,
    /// By the last word of what is called.
    pub calls: HashMap<String, Calls>,
    /// Names an import or an export list writes, which a call does not.
    pub specified: Vec<String>,
    /// Every function this language declares is in `Declarations::functions` unless something
    /// excuses it.
    pub every_function: bool,
}

fn text<'a>(node: Node, source: &'a [u8]) -> std::borrow::Cow<'a, str> {
    String::from_utf8_lossy(&source[node.byte_range()])
}

fn child_of<'a>(roles: &[ChildOf], node: Node<'a>) -> Option<Node<'a>> {
    roles
        .iter()
        .find(|role| role.0 == node.kind())
        .and_then(|role| node.child_by_field_name(role.1))
}

pub fn read(language: &Language, root: Node, source: &[u8]) -> Seen {
    let mut seen = Seen {
        every_function: language.lists_every_function,
        ..Seen::default()
    };
    let mut todo = vec![root];
    while let Some(node) = todo.pop() {
        let mut cursor = node.walk();
        todo.extend(node.named_children(&mut cursor));
        let kind = node.kind();
        if let Some(callee) = child_of(language.callees, node) {
            read_call(language, node, callee, source, &mut seen);
        }
        if let Some(name) = child_of(language.specifiers, node) {
            seen.specified.push(text(name, source).into_owned());
        }
        if language.functions.contains(&kind) {
            read_function(language, node, source, &mut seen);
        } else if language.bodiless.contains(&kind) {
            let name = node.child_by_field_name("name");
            seen.bodiless
                .extend(name.map(|name| text(name, source).into_owned()));
        }
    }
    seen
}

fn is_name(language: &Language, node: Node) -> bool {
    language.variables.contains(&node.kind()) || language.names.contains(&node.kind())
}

fn read_function(language: &Language, node: Node, source: &[u8], seen: &mut Seen) {
    let named = node
        .child_by_field_name("name")
        .or_else(|| {
            node.parent()
                .and_then(|parent| child_of(language.named_by, parent))
        })
        .filter(|name| is_name(language, *name));
    let Some(name) = named else { return };
    let name = text(name, source).into_owned();
    let (Some(_), Some(list)) = (
        node.child_by_field_name("body"),
        node.child_by_field_name("parameters"),
    ) else {
        seen.bodiless.push(name);
        return;
    };
    let Some(parameters) = read_parameters(language, list, source) else {
        // Declared, but not readable: it still claims the name.
        seen.bodiless.push(name);
        return;
    };
    seen.signatures.push(Signature {
        name,
        lines: (node.start_position().row + 1, node.end_position().row + 1),
        parameters,
    });
}

fn read_parameters(
    language: &Language,
    list: Node,
    source: &[u8],
) -> Option<Vec<Option<Parameter>>> {
    let mut parameters = Vec::new();
    let mut cursor = list.walk();
    for parameter in list.named_children(&mut cursor) {
        if language.comments.contains(&parameter.kind()) {
            continue;
        }
        let kind = language
            .parameters
            .iter()
            .find(|kind| kind.0 == parameter.kind())?;
        let pattern = parameter.child_by_field_name(kind.1);
        if pattern.is_some_and(|pattern| language.unaligned.contains(&pattern.kind())) {
            return None;
        }
        let name = pattern.filter(|pattern| language.variables.contains(&pattern.kind()));
        parameters.push(name.map(|name| Parameter {
            name: text(name, source).into_owned(),
            default: parameter.child_by_field_name(kind.2).is_some(),
        }));
    }
    Some(parameters)
}

/// The name a call's callee ends with, unless it is a variable.
fn last_word(callee: &str) -> Option<&str> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let start = callee.trim_end_matches(word).len();
    let name = &callee[start..];
    let variable = callee[..start].ends_with('$');
    (!name.is_empty() && !variable).then_some(name)
}

fn read_call(language: &Language, node: Node, callee: Node, source: &[u8], seen: &mut Seen) {
    let Some(name) = last_word(&text(callee, source)).map(str::to_string) else {
        return;
    };
    let mut calls = Calls {
        count: 1,
        ..Calls::default()
    };
    match read_arguments(language, node, source) {
        Some(arguments) => {
            for argument in arguments {
                let mut position = Position {
                    given: 1,
                    ..Position::default()
                };
                match argument {
                    Some(value) => position.value = Some(value),
                    None => position.varies = true,
                }
                calls.positions.push(position);
            }
        }
        None => calls.unreadable = true,
    }
    match seen.calls.get_mut(&name) {
        Some(known) => known.merge(calls),
        None => {
            seen.calls.insert(name, calls);
        }
    }
}

/// The fixed value of each argument, or `None` where it is something else. `None` altogether for
/// a spread, a named argument, or a list that is not one.
fn read_arguments(language: &Language, call: Node, source: &[u8]) -> Option<Vec<Option<String>>> {
    let list = call.child_by_field_name("arguments")?;
    if language.literals.contains(&list.kind()) {
        return None;
    }
    let mut values = Vec::new();
    let mut cursor = list.walk();
    for argument in list.named_children(&mut cursor) {
        let kind = argument.kind();
        if language.comments.contains(&kind) {
            continue;
        }
        if language.unaligned.contains(&kind) {
            return None;
        }
        let value = match language.named_arguments.iter().find(|role| role.0 == kind) {
            Some(role) => {
                if argument.child_by_field_name(role.1).is_some() {
                    return None;
                }
                let inner = argument.named_child(0)?;
                if language.unaligned.contains(&inner.kind()) {
                    return None;
                }
                inner
            }
            None => argument,
        };
        values.push(fixed(language, value, source));
    }
    Some(values)
}

/// The text of an argument that is the same wherever it is written: a literal or constant with
/// nothing computed inside it, on one short line.
fn fixed(language: &Language, node: Node, source: &[u8]) -> Option<String> {
    let allowed = |kind: &str| {
        language.literals.contains(&kind)
            || language.constants.contains(&kind)
            || language.names.contains(&kind)
    };
    let top = language.literals.contains(&node.kind()) || language.constants.contains(&node.kind());
    if !top || node.byte_range().len() > LONGEST_VALUE * 2 {
        return None;
    }
    let mut todo = vec![node];
    while let Some(node) = todo.pop() {
        if !allowed(node.kind()) {
            return None;
        }
        let mut cursor = node.walk();
        todo.extend(node.named_children(&mut cursor));
    }
    let value = text(node, source);
    (value.len() <= LONGEST_VALUE && !value.contains('\n')).then(|| value.into_owned())
}

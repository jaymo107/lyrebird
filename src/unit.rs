use crate::language::{ChildOf, Declarations, Language, parameters};
use std::borrow::Cow;
use std::collections::BTreeMap;
use tree_sitter::{Node, Parser};

pub struct Function {
    pub file: usize,
    pub name: String,
    pub lines: (usize, usize),
    pub bytes: (usize, usize),
    /// Where the body starts, which is how its `Block` is found again.
    pub body: usize,
    pub shape: Vec<u64>,
    pub names: Vec<u64>,
    pub values: u64,
    pub single_statement: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Returns {
    Never,
    Sometimes,
    Always,
}

pub struct Statement {
    pub lines: (usize, usize),
    pub bytes: (usize, usize),
    pub tokens: usize,
    pub returns: Returns,
    pub only_uses_component: bool,
    /// For a call given no variables, or a re-export, a hash of what it says.
    pub declares: Option<u64>,
    pub shape: u64,
    /// `shape` with the literal items of lists left out.
    pub loose: u64,
    pub names: u64,
    /// Every literal and identifier it writes, which `shape` and `names` leave out.
    pub values: u64,
}

pub struct Block {
    pub file: usize,
    pub start: usize,
    pub function: String,
    pub statements: Vec<Statement>,
}

/// A class, trait or enum, with names written out in full.
pub struct Class {
    pub file: usize,
    pub name: String,
    pub extends: Option<String>,
    pub uses: Vec<String>,
    pub methods: Vec<Method>,
}

pub struct Method {
    pub name: String,
    pub lines: (usize, usize),
    pub bytes: (usize, usize),
    /// Equal for methods with the same code; `None` when the method cannot be moved.
    pub identity: Option<u64>,
    pub modifiers: String,
    pub refers_to: Vec<String>,
    pub calls_on_this: Vec<String>,
    pub relation: bool,
}

#[derive(Default)]
pub struct Parsed {
    pub functions: Vec<Function>,
    pub blocks: Vec<Block>,
    pub classes: Vec<Class>,
}

impl Parsed {
    pub fn extend(&mut self, other: Parsed) {
        self.functions.extend(other.functions);
        self.blocks.extend(other.blocks);
        self.classes.extend(other.classes);
    }
}

#[derive(Default)]
struct Tokens {
    shape: Vec<u64>,
    loose: Vec<u64>,
    quiet: usize,
    names: Vec<u64>,
    values: u64,
    returns: bool,
}

fn hash(language: &Language, text: &str) -> u64 {
    fold(SEED ^ language.id, text.bytes().map(u64::from))
}

pub const SEED: u64 = 0xcbf29ce484222325;

pub fn fold(seed: u64, values: impl IntoIterator<Item = u64>) -> u64 {
    values
        .into_iter()
        .fold(seed, |acc, value| (acc ^ value).wrapping_mul(0x100000001b3))
}

pub fn parse(language: &Language, source: &[u8], file: usize) -> Parsed {
    let mut parser = Parser::new();
    parser
        .set_language(&language.grammar)
        .expect("grammar matches the tree-sitter version");
    let mut parsed = Parsed::default();
    if let Some(tree) = parser.parse((language.prepare)(source), None) {
        collect(
            language,
            tree.root_node(),
            None,
            source,
            file,
            "",
            &mut parsed,
        );
        if let Some(classes) = language.traits {
            parsed.classes = classes(tree.root_node(), source);
            parsed
                .classes
                .iter_mut()
                .for_each(|class| class.file = file);
        }
    }
    parsed
}

/// `with_calls` also reads the functions and calls, which only the repository's own files need.
pub fn declarations(
    language: &Language,
    path: &str,
    source: &[u8],
    with_calls: bool,
) -> Option<Declarations> {
    let find = language.declarations?;
    let mut parser = Parser::new();
    parser
        .set_language(&language.grammar)
        .expect("grammar matches the tree-sitter version");
    let tree = parser.parse((language.prepare)(source), None)?;
    let mut found = find(path, tree.root_node(), source);
    if with_calls {
        found.seen = parameters::read(language, tree.root_node(), source);
    }
    Some(found)
}

/// `declarations`, then `blank_comments` from the same tree, so that a file is parsed once.
pub fn declarations_and_blank(
    language: &Language,
    path: &str,
    source: &mut [u8],
    with_calls: bool,
) -> Option<Declarations> {
    let find = language.declarations?;
    let mut parser = Parser::new();
    parser
        .set_language(&language.grammar)
        .expect("grammar matches the tree-sitter version");
    let tree = parser.parse((language.prepare)(source), None)?;
    let mut found = find(path, tree.root_node(), source);
    if with_calls {
        found.seen = parameters::read(language, tree.root_node(), source);
    }
    blank(language, tree.root_node(), source);
    Some(found)
}

/// Overwrites comments with spaces, so that what they say does not count as written.
pub fn blank_comments(language: &Language, source: &mut [u8]) {
    let mut parser = Parser::new();
    parser
        .set_language(&language.grammar)
        .expect("grammar matches the tree-sitter version");
    let Some(tree) = parser.parse((language.prepare)(source), None) else {
        return;
    };
    blank(language, tree.root_node(), source);
}

fn blank(language: &Language, root: Node, source: &mut [u8]) {
    let mut todo = vec![root];
    while let Some(node) = todo.pop() {
        if language.comments.contains(&node.kind()) {
            source[node.byte_range()].fill(b' ');
            continue;
        }
        let mut cursor = node.walk();
        todo.extend(node.children(&mut cursor));
    }
}

fn is_child(roles: &[ChildOf], node: Node, parent: Option<Node>) -> bool {
    parent.is_some_and(|parent| field(roles, parent).is_some_and(|child| child.id() == node.id()))
}

fn field<'a>(roles: &[ChildOf], parent: Node<'a>) -> Option<Node<'a>> {
    roles
        .iter()
        .find(|role| role.0 == parent.kind())
        .and_then(|role| parent.child_by_field_name(role.1))
}

fn collect(
    language: &Language,
    node: Node,
    parent: Option<Node>,
    source: &[u8],
    file: usize,
    enclosing: &str,
    parsed: &mut Parsed,
) {
    let name;
    let mut enclosing = enclosing;
    if language.functions.contains(&node.kind()) {
        name = node
            .child_by_field_name("name")
            .or_else(|| field(language.named_by, parent?))
            .map(|name| text(name, source))
            .or_else(|| tag(language, node, source))
            .unwrap_or(Cow::Borrowed("callback"));
        enclosing = &name;
        if let Some(function) = function(language, node, source, file, enclosing) {
            parsed.functions.push(function);
        }
    }
    if language.blocks.contains(&node.kind()) {
        parsed.blocks.extend(
            statements(language, node)
                .split(|statement| is_slot(language, *statement, source))
                .filter(|run| !run.is_empty())
                .map(|run| block(language, node, run, source, file, enclosing)),
        );
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect(language, child, Some(node), source, file, enclosing, parsed);
    }
}

fn tag<'a>(language: &Language, node: Node, source: &'a [u8]) -> Option<Cow<'a, str>> {
    let header = node
        .child(0)
        .filter(|child| language.headers.contains(&child.kind()))?;
    let name = text(header.named_child(0)?, source);
    Some(Cow::Owned(format!("<{name}>")))
}

/// A tag with nothing inside it for a component that already exists has nothing left to extract.
fn only_uses_component(language: &Language, node: Node, source: &[u8]) -> bool {
    let name = node
        .child(0)
        .filter(|header| language.headers.contains(&header.kind()))
        .and_then(|header| header.named_child(0))
        .map(|name| text(name, source));
    let is_component = |name: &str| name.contains(|c: char| c == '-' || c.is_uppercase());
    language.markup
        && name.is_some_and(|name| is_component(&name))
        && statements(language, node).is_empty()
}

/// A slot only works directly inside the component it fills, so it cannot be moved into another.
fn is_slot(language: &Language, node: Node, source: &[u8]) -> bool {
    let Some(header) = node.child(0).filter(|_| !language.slots.is_empty()) else {
        return false;
    };
    let mut cursor = header.walk();
    header.named_children(&mut cursor).any(|attribute| {
        let name = text(attribute, source);
        language.slots.iter().any(|slot| name.starts_with(slot))
    })
}

fn function(
    language: &Language,
    node: Node,
    source: &[u8],
    file: usize,
    name: &str,
) -> Option<Function> {
    let body = node
        .child_by_field_name("body")
        .or(language.markup.then_some(node))
        .filter(|body| language.blocks.contains(&body.kind()))?;
    let children = statements(language, body).len();
    let one_line = node.start_position().row == node.end_position().row;
    let wraps_whole_file = children == 1 && node.parent().is_some_and(|p| p.parent().is_none());
    let unmovable = one_line || wraps_whole_file || is_slot(language, node, source);
    if children == 0 || (language.markup && unmovable) {
        return None;
    }
    let mut tokens = Tokens::default();
    walk(
        language,
        node,
        None,
        source,
        node.child_by_field_name("name"),
        &mut tokens,
    );
    Some(Function {
        file,
        name: name.to_string(),
        lines: lines(node),
        bytes: (node.start_byte(), node.end_byte()),
        body: body.start_byte(),
        shape: tokens.shape,
        names: tokens.names,
        values: tokens.values,
        single_statement: !language.markup && children == 1,
    })
}

fn block(
    language: &Language,
    node: Node,
    statements: &[Node],
    source: &[u8],
    file: usize,
    function: &str,
) -> Block {
    let statements = statements
        .iter()
        .map(|&statement| {
            let mut tokens = Tokens::default();
            walk(language, statement, None, source, None, &mut tokens);
            Statement {
                lines: lines(statement),
                bytes: (statement.start_byte(), statement.end_byte()),
                tokens: tokens.shape.len(),
                returns: returns(language, statement, tokens.returns),
                only_uses_component: only_uses_component(language, statement, source),
                declares: declares(language, statement, source),
                loose: fold(0, tokens.loose),
                shape: fold(0, tokens.shape),
                names: fold(0, tokens.names),
                values: tokens.values,
            }
        })
        .collect();
    Block {
        file,
        start: node.start_byte(),
        function: function.to_string(),
        statements,
    }
}

fn declares(language: &Language, statement: Node, source: &[u8]) -> Option<u64> {
    let reexport = language.reexports.contains(&statement.kind())
        && statement.child_by_field_name("source").is_some();
    let only_call = || {
        statement
            .named_child(0)
            .filter(|_| language.expressions.contains(&statement.kind()))
            .filter(|call| language.calls.contains(&call.kind()))
            .is_some_and(|call| !any_inside(call, |inner| passes_variables(language, inner)))
    };
    if !reexport && !only_call() {
        return None;
    }
    let written = source[statement.byte_range()]
        .iter()
        .filter(|byte| !byte.is_ascii_whitespace());
    Some(fold(0, written.map(|byte| u64::from(*byte))))
}

/// Whether any call in a chain is given a variable. What it is called on does not count.
fn passes_variables(language: &Language, node: Node) -> bool {
    let arguments = node.child_by_field_name("arguments");
    let variable = |inner: Node| language.variables.contains(&inner.kind());
    arguments.is_some_and(|arguments| any_inside(arguments, variable))
}

/// Whether `found` holds for the node or anything inside it. One cursor, because this runs for
/// every call statement and some hold a whole file.
fn any_inside(node: Node, mut found: impl FnMut(Node) -> bool) -> bool {
    let mut cursor = node.walk();
    loop {
        if found(cursor.node()) {
            return true;
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return false;
            }
        }
    }
}

fn returns(language: &Language, statement: Node, contains_return: bool) -> Returns {
    if language.returns.contains(&statement.kind()) {
        return Returns::Always;
    }
    match contains_return {
        true => Returns::Sometimes,
        false => Returns::Never,
    }
}

fn statements<'a>(language: &Language, block: Node<'a>) -> Vec<Node<'a>> {
    let mut cursor = block.walk();
    block
        .named_children(&mut cursor)
        .filter(|child| {
            !language.ignored.contains(&child.kind()) && !language.headers.contains(&child.kind())
        })
        .collect()
}

fn lines(node: Node) -> (usize, usize) {
    (node.start_position().row + 1, node.end_position().row + 1)
}

fn text<'a>(node: Node, source: &'a [u8]) -> Cow<'a, str> {
    String::from_utf8_lossy(&source[node.byte_range()])
}

pub fn words(text: &str) -> impl Iterator<Item = &str> {
    let in_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '-');
    let mut rest = text;
    std::iter::from_fn(move || {
        rest = rest.trim_start();
        let first = rest.chars().next()?;
        let length = match in_word(first) {
            true => rest.find(|c| !in_word(c)).unwrap_or(rest.len()),
            false => first.len_utf8(),
        };
        let (word, after) = rest.split_at(length);
        rest = after;
        Some(word)
    })
}

impl Tokens {
    fn push_shape(&mut self, token: u64) {
        self.shape.push(token);
        if self.quiet == 0 {
            self.loose.push(token);
        }
    }
}

fn only_literals(language: &Language, node: Node) -> bool {
    if language.literals.contains(&node.kind()) {
        return true;
    }
    let mut cursor = node.walk();
    let mut children = node.named_children(&mut cursor).peekable();
    children.peek().is_some() && children.all(|child| only_literals(language, child))
}

fn is_operator(kind: &str) -> bool {
    kind.chars().all(|c| "+-*/%=<>!&|^~?.:@".contains(c))
}

fn leaf_label(
    language: &Language,
    node: Node,
    parent: Option<Node>,
    source: &[u8],
) -> Option<(&'static str, bool)> {
    let kind = node.kind();
    if language.variables.contains(&kind) {
        if is_child(language.called, node, parent) {
            return Some(("id", true));
        }
        let this = source[node.byte_range()] == *language.receiver.as_bytes();
        return Some((if this { "this" } else { "var" }, false));
    }
    if language.literals.contains(&kind) {
        return Some(("lit", false));
    }
    let known = language.names.contains(&kind) || language.fixed.contains(&kind);
    known.then_some(("id", true))
}

fn walk(
    language: &Language,
    node: Node,
    parent: Option<Node>,
    source: &[u8],
    skip: Option<Node>,
    out: &mut Tokens,
) {
    let kind = node.kind();
    if language.ignored.contains(&kind) || skip.is_some_and(|skipped| skipped.id() == node.id()) {
        return;
    }
    if node.child_count() == 0 && !language.variables.contains(&kind) {
        out.values = fold(out.values, [hash(language, &text(node, source))]);
    }
    if !node.is_named() {
        if is_operator(kind) {
            out.push_shape(hash(language, kind));
            out.names.push(hash(language, kind));
        }
        return;
    }
    if let Some((label, keeps_text)) = leaf_label(language, node, parent, source) {
        let blanked = hash(language, label);
        let kept = if !keeps_text {
            blanked
        } else if language.markup {
            fold(
                language.id,
                words(&text(node, source)).map(|word| hash(language, word)),
            )
        } else {
            hash(language, &text(node, source))
        };
        out.push_shape(if language.fixed.contains(&kind) {
            kept
        } else {
            blanked
        });
        out.names.push(kept);
        if label == "lit" {
            out.values = fold(out.values, [hash(language, &text(node, source))]);
        }
        return;
    }
    out.push_shape(hash(language, kind));
    out.names.push(hash(language, kind));
    let returned = out.returns || language.returns.contains(&kind);
    let in_list = language.lists.contains(&kind);
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        let quiet = usize::from(in_list && child.is_named() && only_literals(language, child));
        out.quiet += quiet;
        walk(language, child, Some(node), source, skip, out);
        out.quiet -= quiet;
    }
    let own_returns = language.functions.contains(&kind) || language.closures.contains(&kind);
    out.returns = returned || (out.returns && !own_returns);
}

pub struct Leaf {
    pub start: usize,
    pub fixed: bool,
    /// A variable, or a literal that may name one inside it.
    pub mentions: bool,
    /// A variable that is given a value here.
    pub written: bool,
    pub text: String,
}

/// Where each token starts and a hash of its text.
pub type Placed = Vec<(usize, u64)>;

/// Also returns every token, so that a file is parsed once.
pub fn leaves(language: &Language, source: &[u8]) -> (Vec<Leaf>, Placed) {
    let mut parser = Parser::new();
    parser
        .set_language(&language.grammar)
        .expect("grammar matches the tree-sitter version");
    let mut found = Vec::new();
    let mut tokens = Placed::new();
    if let Some(tree) = parser.parse((language.prepare)(source), None) {
        collect_tokens(language, tree.root_node(), source, &mut tokens);
        collect_leaves(
            language,
            tree.root_node(),
            None,
            source,
            None,
            false,
            &mut found,
        );
    }
    (found, tokens)
}

/// Every token but comments. Unlike the leaves it keeps operators, and a literal is taken whole so
/// that the spaces inside it count.
fn collect_tokens(language: &Language, node: Node, source: &[u8], found: &mut Placed) {
    let kind = node.kind();
    if language.comments.contains(&kind) {
        return;
    }
    if node.child_count() > 0 && !language.literals.contains(&kind) {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            collect_tokens(language, child, source, found);
        }
        return;
    }
    let mut written = source[node.byte_range()].to_vec();
    if language.reflowed.contains(&kind) {
        let words = written.split(u8::is_ascii_whitespace);
        written = words
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(&b' ');
    }
    if !written.is_empty() {
        let hash = fold(SEED, written.into_iter().map(u64::from));
        found.push((node.start_byte(), hash));
    }
}

fn collect_leaves(
    language: &Language,
    node: Node,
    parent: Option<Node>,
    source: &[u8],
    skip: Option<Node>,
    written: bool,
    found: &mut Vec<Leaf>,
) {
    if language.ignored.contains(&node.kind())
        || skip.is_some_and(|skipped| skipped.id() == node.id())
    {
        return;
    }
    let keyword = node.child_count() == 0 && text(node, source).starts_with(char::is_alphabetic);
    if keyword || leaf_label(language, node, parent, source).is_some() {
        let value = text(node, source);
        let value = match language.markup {
            true => {
                let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
                value.trim_matches('"').to_string()
            }
            false => value.into_owned(),
        };
        let variable = language.variables.contains(&node.kind());
        found.push(Leaf {
            start: node.start_byte(),
            fixed: language.fixed.contains(&node.kind()),
            mentions: variable || language.literals.contains(&node.kind()),
            written: written && variable,
            text: value,
        });
        return;
    }
    let skip = if language.functions.contains(&node.kind()) {
        node.child_by_field_name("name")
    } else {
        None
    };
    let target = field(language.assigns, node).map(|child| child.id());
    let mut cursor = node.walk();
    for (at, child) in node.children(&mut cursor).enumerate() {
        let written = match node.kind() {
            kind if language.through.contains(&kind) => false,
            kind if language.bases.contains(&kind) => written && at == 0,
            _ => written || target == Some(child.id()),
        };
        collect_leaves(language, child, Some(node), source, skip, written, found);
    }
}

pub type Signatures = BTreeMap<usize, Vec<u64>>;

pub fn signatures<'a>(languages: impl Iterator<Item = &'a Language>, source: &[u8]) -> Signatures {
    let mut found = Signatures::new();
    for language in languages {
        for (line, tokens) in line_signatures(language, source) {
            found.entry(line).or_default().extend(tokens);
        }
    }
    found
}

fn line_signatures(language: &Language, source: &[u8]) -> Signatures {
    let mut parser = Parser::new();
    parser
        .set_language(&language.grammar)
        .expect("grammar matches the tree-sitter version");
    let mut found = Signatures::new();
    if let Some(tree) = parser.parse((language.prepare)(source), None) {
        collect_signatures(language, tree.root_node(), None, source, &mut found);
    }
    found
}

fn collect_signatures(
    language: &Language,
    node: Node,
    parent: Option<Node>,
    source: &[u8],
    found: &mut Signatures,
) {
    let kind = node.kind();
    if language.ignored.contains(&kind) {
        return;
    }
    let line = node.start_position().row + 1;
    let closes = language.headers.contains(&kind) && language.fixed.contains(&kind);
    if closes {
        return;
    }
    if language.markup && leaf_label(language, node, parent, source).is_some() {
        for (offset, part) in text(node, source).split('\n').enumerate() {
            let tokens: Vec<u64> = words(part).map(|word| hash(language, word)).collect();
            if !tokens.is_empty() {
                found.entry(line + offset).or_default().extend(tokens);
            }
        }
        return;
    }
    if let Some((label, keeps_text)) = leaf_label(language, node, parent, source) {
        let keeps_text = keeps_text || language.literals.contains(&kind);
        let token = if keeps_text {
            hash(language, &text(node, source))
        } else {
            hash(language, label)
        };
        found.entry(line).or_default().push(token);
        return;
    }
    if node.child_count() == 0 {
        let word = text(node, source);
        if is_operator(kind) || word.starts_with(char::is_alphabetic) {
            found.entry(line).or_default().push(hash(language, &word));
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_signatures(language, child, Some(node), source, found);
    }
}

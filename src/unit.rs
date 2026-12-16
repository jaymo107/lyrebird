use crate::language::{ChildOf, Language};
use std::borrow::Cow;
use std::collections::BTreeMap;
use tree_sitter::{Node, Parser};

pub struct Function {
    pub file: usize,
    pub name: String,
    pub lines: (usize, usize),
    pub bytes: (usize, usize),
    pub shape: Vec<u64>,
    pub names: Vec<u64>,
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
    pub shape: u64,
    pub names: u64,
}

pub struct Block {
    pub file: usize,
    pub function: String,
    pub statements: Vec<Statement>,
}

#[derive(Default)]
pub struct Parsed {
    pub functions: Vec<Function>,
    pub blocks: Vec<Block>,
}

#[derive(Default)]
struct Tokens {
    shape: Vec<u64>,
    names: Vec<u64>,
    returns: bool,
}

fn hash(language: &Language, text: &str) -> u64 {
    fold(
        0xcbf29ce484222325 ^ language.id,
        text.bytes().map(u64::from),
    )
}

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
    let source = &language.code(source);
    if let Some(tree) = parser.parse(source, None) {
        collect(
            language,
            tree.root_node(),
            None,
            source,
            file,
            "",
            &mut parsed,
        );
    }
    parsed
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
            .map_or(Cow::Borrowed("callback"), |name| text(name, source));
        enclosing = &name;
        if let Some(function) = function(language, node, source, file, enclosing) {
            parsed.functions.push(function);
        }
    }
    if language.blocks.contains(&node.kind()) {
        parsed
            .blocks
            .push(block(language, node, source, file, enclosing));
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect(language, child, Some(node), source, file, enclosing, parsed);
    }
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
        .filter(|body| language.blocks.contains(&body.kind()))?;
    if statements(language, body).is_empty() {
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
        shape: tokens.shape,
        names: tokens.names,
        single_statement: statements(language, body).len() == 1,
    })
}

fn block(language: &Language, node: Node, source: &[u8], file: usize, function: &str) -> Block {
    let statements = statements(language, node)
        .into_iter()
        .map(|statement| {
            let mut tokens = Tokens::default();
            walk(language, statement, None, source, None, &mut tokens);
            Statement {
                lines: lines(statement),
                bytes: (statement.start_byte(), statement.end_byte()),
                tokens: tokens.shape.len(),
                returns: returns(language, statement, tokens.returns),
                shape: fold(0, tokens.shape),
                names: fold(0, tokens.names),
            }
        })
        .collect();
    Block {
        file,
        function: function.to_string(),
        statements,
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
        .filter(|child| !language.ignored.contains(&child.kind()))
        .collect()
}

fn lines(node: Node) -> (usize, usize) {
    (node.start_position().row + 1, node.end_position().row + 1)
}

fn text<'a>(node: Node, source: &'a [u8]) -> Cow<'a, str> {
    String::from_utf8_lossy(&source[node.byte_range()])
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
    language.names.contains(&kind).then_some(("id", true))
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
    if !node.is_named() {
        if is_operator(kind) {
            out.shape.push(hash(language, kind));
            out.names.push(hash(language, kind));
        }
        return;
    }
    if let Some((label, keeps_text)) = leaf_label(language, node, parent, source) {
        out.shape.push(hash(language, label));
        out.names.push(if keeps_text {
            hash(language, &text(node, source))
        } else {
            hash(language, label)
        });
        return;
    }
    out.shape.push(hash(language, kind));
    out.names.push(hash(language, kind));
    let returned = out.returns || language.returns.contains(&kind);
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk(language, child, Some(node), source, skip, out);
    }
    let own_returns = language.functions.contains(&kind) || language.closures.contains(&kind);
    out.returns = returned || (out.returns && !own_returns);
}

pub fn leaves(language: &Language, source: &[u8], bytes: (usize, usize)) -> Vec<String> {
    let mut parser = Parser::new();
    parser
        .set_language(&language.grammar)
        .expect("grammar matches the tree-sitter version");
    let mut found = Vec::new();
    let source = &language.code(source);
    if let Some(tree) = parser.parse(source, None) {
        collect_leaves(
            language,
            tree.root_node(),
            None,
            source,
            bytes,
            None,
            &mut found,
        );
    }
    found
}

fn collect_leaves(
    language: &Language,
    node: Node,
    parent: Option<Node>,
    source: &[u8],
    bytes: (usize, usize),
    skip: Option<Node>,
    found: &mut Vec<String>,
) {
    if node.end_byte() <= bytes.0
        || node.start_byte() >= bytes.1
        || language.ignored.contains(&node.kind())
        || skip.is_some_and(|skipped| skipped.id() == node.id())
    {
        return;
    }
    let keyword = node.child_count() == 0 && text(node, source).starts_with(char::is_alphabetic);
    if keyword || leaf_label(language, node, parent, source).is_some() {
        found.push(text(node, source).into_owned());
        return;
    }
    let skip = if language.functions.contains(&node.kind()) {
        node.child_by_field_name("name")
    } else {
        None
    };
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_leaves(language, child, Some(node), source, bytes, skip, found);
    }
}

pub type Signatures = BTreeMap<usize, Vec<u64>>;

pub fn line_signatures(language: &Language, source: &[u8]) -> Signatures {
    let mut parser = Parser::new();
    parser
        .set_language(&language.grammar)
        .expect("grammar matches the tree-sitter version");
    let mut found = Signatures::new();
    let source = &language.code(source);
    if let Some(tree) = parser.parse(source, None) {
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

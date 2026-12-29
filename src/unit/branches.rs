use super::{Language, Node, SEED, any_inside, fold, hash, lines, text};
use std::collections::HashSet;

const LEAST_ARMS: usize = 3;
const MOST_RESULTS: usize = 2;
const EQUALS: [&str; 2] = ["==", "==="];
const NOT_A_LOOKUP: [&str; 14] = [
    "<", ">", "<=", ">=", "<=>", "!=", "!==", "<>", "!", "&&", "||", "and", "or", "xor",
];

/// A `switch` or an if/elseif chain whose arms are the same code apart from values.
pub struct Branches {
    pub file: usize,
    pub function: String,
    pub span: (usize, usize),
    /// Each arm's lines and bytes.
    pub arms: Vec<((usize, usize), (usize, usize))>,
    pub default_lines: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Switch,
    Chain,
}

struct Arm<'a> {
    node: Node<'a>,
    test: Option<Node<'a>>,
    lines: (usize, usize),
    bytes: (usize, usize),
    key: u64,
    values: Vec<String>,
    /// How many of `values` are in the test.
    tests: usize,
}

pub fn find(
    language: &Language,
    node: Node,
    parent: Option<Node>,
    source: &[u8],
    file: usize,
    function: &str,
) -> Vec<Branches> {
    if language.ifs.is_empty() {
        return Vec::new();
    }
    let kind = node.kind();
    let mut found = Vec::new();
    if language.switches.contains(&kind) {
        found.extend(switch(language, node, source));
    }
    let continues_chain = parent
        .is_some_and(|p| language.ifs.contains(&p.kind()) || language.elses.contains(&p.kind()));
    if language.ifs.contains(&kind) && !continues_chain {
        found.extend(chain(language, node, source));
    }
    for branches in &mut found {
        branches.file = file;
        branches.function = function.to_string();
    }
    found
}

fn switch(language: &Language, node: Node, source: &[u8]) -> Option<Branches> {
    let body = node.child_by_field_name("body")?;
    let mut cursor = body.walk();
    let (cases, others): (Vec<Node>, Vec<Node>) = body
        .named_children(&mut cursor)
        .filter(|child| !language.ignored.contains(&child.kind()))
        .partition(|child| language.cases.contains(&child.kind()));
    if cases.len() < LEAST_ARMS {
        return None;
    }
    let arms = arms(language, &cases, source);
    let exits = arms
        .first()
        .is_some_and(|first| ends_in_exit(language, first));
    let default_lines = others.iter().map(|other| span_lines(lines(*other))).sum();
    (exits && is_lookup(language, &arms, Shape::Switch))
        .then(|| branches(lines(node), &arms, default_lines))
}

fn chain(language: &Language, head: Node, source: &[u8]) -> Option<Branches> {
    let mut nodes = vec![head];
    let mut default_lines = 0;
    let mut current = head;
    loop {
        let mut next = None;
        let mut cursor = current.walk();
        for child in current.children(&mut cursor) {
            if language.ifs.contains(&child.kind()) {
                nodes.push(child);
            } else if language.elses.contains(&child.kind()) {
                match else_if(language, child) {
                    Some(inner) => next = Some(inner),
                    None => default_lines = span_lines(lines(child)),
                }
            }
        }
        let Some(inner) = next else { break };
        nodes.push(inner);
        current = inner;
    }
    if nodes.len() < LEAST_ARMS {
        return None;
    }
    let arms = arms(language, &nodes, source);
    is_lookup(language, &arms, Shape::Chain).then(|| branches(lines(head), &arms, default_lines))
}

fn else_if<'a>(language: &Language, clause: Node<'a>) -> Option<Node<'a>> {
    let mut cursor = clause.walk();
    let mut inside = clause
        .named_children(&mut cursor)
        .filter(|child| !language.ignored.contains(&child.kind()));
    let only = inside.next().filter(|_| inside.next().is_none())?;
    language.ifs.contains(&only.kind()).then_some(only)
}

fn branches(span: (usize, usize), arms: &[Arm], default_lines: usize) -> Branches {
    Branches {
        file: 0,
        function: String::new(),
        span,
        arms: arms.iter().map(|arm| (arm.lines, arm.bytes)).collect(),
        default_lines,
    }
}

fn span_lines(lines: (usize, usize)) -> usize {
    lines.1 - lines.0 + 1
}

fn arms<'a>(language: &Language, nodes: &[Node<'a>], source: &[u8]) -> Vec<Arm<'a>> {
    nodes
        .iter()
        .map(|node| arm(language, *node, source))
        .collect()
}

/// An arm's key is everything it says except its values, which go in `values` in order.
fn arm<'a>(language: &Language, node: Node<'a>, source: &[u8]) -> Arm<'a> {
    let mut cursor = node.walk();
    let test = node
        .named_children(&mut cursor)
        .find(|child| !language.ignored.contains(&child.kind()));
    let start = test.unwrap_or(node);
    let mut arm = Arm {
        node,
        test,
        lines: lines(node),
        bytes: (start.start_byte(), node.end_byte()),
        key: SEED,
        values: Vec::new(),
        tests: 0,
    };
    let is_if = language.ifs.contains(&node.kind());
    let mut started = test.is_none();
    for child in node.children(&mut cursor) {
        started |= test.is_some_and(|test| test.id() == child.id());
        // What comes before the test is the keyword, which `if` and `elseif` spell differently.
        let rest_of_chain = is_if
            && (language.ifs.contains(&child.kind()) || language.elses.contains(&child.kind()));
        if !started || rest_of_chain {
            continue;
        }
        key_tokens(language, child, source, &mut arm);
        arm.lines.1 = lines(child).1;
        arm.bytes.1 = child.end_byte();
        if test.is_some_and(|test| test.id() == child.id()) {
            arm.tests = arm.values.len();
        }
    }
    arm
}

fn key_tokens(language: &Language, node: Node, source: &[u8], arm: &mut Arm) {
    let kind = node.kind();
    if language.ignored.contains(&kind) {
        return;
    }
    if is_value(language, node) {
        arm.key = fold(arm.key, [hash(language, "lit")]);
        arm.values.push(text(node, source).into_owned());
        return;
    }
    if node.child_count() == 0 {
        arm.key = fold(arm.key, [hash(language, &text(node, source))]);
        return;
    }
    arm.key = fold(arm.key, [hash(language, kind)]);
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        key_tokens(language, child, source, arm);
    }
}

fn is_value(language: &Language, node: Node) -> bool {
    let kind = node.kind();
    (language.literals.contains(&kind) || language.constants.contains(&kind))
        && !any_inside(node, |inner| language.variables.contains(&inner.kind()))
}

fn ends_in_exit(language: &Language, arm: &Arm) -> bool {
    let mut last = last_statement(language, arm.node);
    while let Some(statement) = last.filter(|s| language.blocks.contains(&s.kind())) {
        last = last_statement(language, statement);
    }
    last.is_some_and(|statement| language.exits.contains(&statement.kind()))
}

fn last_statement<'a>(language: &Language, parent: Node<'a>) -> Option<Node<'a>> {
    let mut cursor = parent.walk();
    parent
        .named_children(&mut cursor)
        .filter(|child| !language.ignored.contains(&child.kind()))
        .last()
}

/// The arms are one lookup: the same code, one tested value that differs, one or two results.
fn is_lookup(language: &Language, arms: &[Arm], shape: Shape) -> bool {
    let first = &arms[0];
    let same_shape = arms
        .iter()
        .all(|arm| arm.key == first.key && arm.values.len() == first.values.len());
    if !same_shape || first.tests != 1 || !tests_equality(language, first, shape) {
        return false;
    }
    let tested: HashSet<&str> = arms.iter().map(|arm| arm.values[0].as_str()).collect();
    if tested.len() != arms.len() {
        return false;
    }
    let results = (1..first.values.len())
        .filter(|&at| arms.iter().any(|arm| arm.values[at] != first.values[at]))
        .count();
    (1..=MOST_RESULTS).contains(&results)
}

fn tests_equality(language: &Language, first: &Arm, shape: Shape) -> bool {
    let Some(test) = first.test else {
        return false;
    };
    if shape == Shape::Switch {
        return is_value(language, test);
    }
    let token = |names: &[&str]| {
        any_inside(test, |inner| {
            inner.child_count() == 0 && names.contains(&inner.kind())
        })
    };
    token(&EQUALS) && !token(&NOT_A_LOOKUP)
}

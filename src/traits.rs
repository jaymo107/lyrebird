//! Prices identical methods as one trait that each class holding a copy uses.

use crate::component::LEAST_SAVING;
use crate::matching::{Group, Kind, Member, Tier};
use crate::unit::{Class, Method};
use std::collections::{BTreeMap, HashMap, HashSet};

// The trait file: opening tag, namespace, imports, declaration and braces.
const TRAIT_FILE_LINES: usize = 8;
const USE_LINES: usize = 1;
const IMPORT_LINES: usize = 1;

/// One method in one class.
type Copy<'a> = (usize, &'a Method);

struct Classes<'a> {
    all: &'a [Class],
    named: HashMap<&'a str, Vec<usize>>,
}

impl<'a> Classes<'a> {
    fn new(all: &'a [Class]) -> Self {
        let mut named: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, class) in all.iter().enumerate() {
            named.entry(&class.name).or_default().push(index);
        }
        Classes { all, named }
    }

    /// The classes and traits these names lead to, following their own traits and, when
    /// `inherited`, their parents.
    fn reached(&self, names: Vec<&'a String>, inherited: bool) -> Vec<&'a Class> {
        let mut todo = names;
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        while let Some(name) = todo.pop() {
            if !seen.insert(name) {
                continue;
            }
            for &index in self.named.get(name.as_str()).into_iter().flatten() {
                let class = &self.all[index];
                todo.extend(&class.uses);
                todo.extend(class.extends.as_ref().filter(|_| inherited));
                found.push(class);
            }
        }
        found
    }

    /// Larastan stops recognising a relationship that is moved into a trait.
    fn is_relation(&self, (class, method): Copy<'a>) -> bool {
        if method.relation {
            return true;
        }
        if method.calls_on_this.is_empty() {
            return false;
        }
        let lineage = self.reached(vec![&self.all[class].name], true);
        let mut todo: Vec<&str> = method.calls_on_this.iter().map(String::as_str).collect();
        let mut seen = HashSet::new();
        while let Some(name) = todo.pop() {
            if !seen.insert(name) {
                continue;
            }
            for method in lineage.iter().flat_map(|class| &class.methods) {
                if method.name != name {
                    continue;
                }
                if method.relation {
                    return true;
                }
                todo.extend(method.calls_on_this.iter().map(String::as_str));
            }
        }
        false
    }

    fn gets_from_a_trait(&self, (class, method): Copy<'a>) -> bool {
        let traits = self.reached(self.all[class].uses.iter().collect(), false);
        traits
            .iter()
            .flat_map(|used| &used.methods)
            .any(|other| other.name == method.name)
    }

    fn safe(&self, copies: &[Copy<'a>]) -> bool {
        let first = copies[0].1;
        copies.iter().all(|&copy| {
            copy.1.modifiers == first.modifiers
                && copy.1.refers_to == first.refers_to
                && !self.gets_from_a_trait(copy)
                && !self.is_relation(copy)
        })
    }

    /// Identical methods that can move, gathered by the set of classes that hold them.
    fn moves(&self) -> BTreeMap<Vec<usize>, Vec<Vec<Copy<'a>>>> {
        let mut identical: BTreeMap<u64, Vec<Copy>> = BTreeMap::new();
        for (index, class) in self.all.iter().enumerate() {
            for method in &class.methods {
                if let Some(identity) = method.identity {
                    identical.entry(identity).or_default().push((index, method));
                }
            }
        }
        let mut moves: BTreeMap<Vec<usize>, Vec<Vec<Copy>>> = BTreeMap::new();
        for copies in identical.into_values() {
            if copies.len() > 1 && self.safe(&copies) {
                let holders = copies.iter().map(|copy| copy.0).collect();
                moves.entry(holders).or_default().push(copies);
            }
        }
        moves
    }

    /// The lines a trait for these methods takes out, and the lines it adds.
    fn price(&self, holders: &[usize], methods: &[Vec<Copy>]) -> (usize, usize, usize) {
        let namespace = |index: usize| self.all[index].name.rsplit_once('\\').map(|n| n.0);
        let elsewhere = holders
            .iter()
            .filter(|&&holder| namespace(holder) != namespace(holders[0]))
            .count();
        let (mut saved, mut lines) = (0, 0);
        for copies in methods {
            let lengths = copies
                .iter()
                .map(|copy| copy.1.lines.1 - copy.1.lines.0 + 1);
            let longest = lengths.clone().max().unwrap_or(0);
            saved += lengths.sum::<usize>() - longest;
            lines += longest;
        }
        let cost = TRAIT_FILE_LINES + holders.len() * USE_LINES + elsewhere * IMPORT_LINES;
        (saved, cost, lines)
    }
}

/// Where the methods of each move are, to find the groups that report the same code.
#[derive(Default)]
struct Spans {
    files: HashMap<String, Vec<(Member, usize, usize)>>,
}

impl Spans {
    /// The move whose methods hold every member of the group, no two members in the same one.
    fn holding(&self, group: &Group) -> Option<usize> {
        let mut used = HashSet::new();
        let mut owner = None;
        for member in &group.members {
            let spans = self.files.get(member.path.as_str())?;
            let (_, number, span) = spans.iter().find(|span| span.0.contains(member))?;
            if *owner.get_or_insert(*number) != *number || !used.insert(*span) {
                return None;
            }
        }
        owner
    }
}

/// Gives identical methods their price as a trait. Where that pays, it replaces the groups made
/// of the same code; where it does not, those groups save nothing.
pub fn reprice(groups: &mut Vec<Group>, classes: &[Class], files: &[String]) {
    let classes = Classes::new(classes);
    let mut spans = Spans::default();
    let mut traits = Vec::new();
    for (number, (holders, methods)) in classes.moves().into_iter().enumerate() {
        let mut members: Vec<Member> = methods
            .iter()
            .flatten()
            .map(|&(class, method)| Member {
                path: files[classes.all[class].file].clone(),
                start: method.lines.0,
                end: method.lines.1,
                name: method.name.clone(),
                bytes: method.bytes,
                unused: false,
            })
            .collect();
        members.sort_by(|a, b| (&a.path, a.start).cmp(&(&b.path, b.start)));
        for (span, member) in members.iter().enumerate() {
            spans.files.entry(member.path.clone()).or_default().push((
                member.clone(),
                number,
                span,
            ));
        }
        let (saved, cost, lines) = classes.price(&holders, &methods);
        traits.push((saved >= cost + LEAST_SAVING).then(|| Group {
            id: String::new(),
            dismissed: false,
            kind: Kind::Functions,
            tier: Tier::Exact,
            evidence: f64::MAX,
            similarity: 1.0,
            lines,
            removable: saved - cost,
            differs: String::new(),
            members,
            parts: Vec::new(),
            trait_classes: Some(holders.len()),
            apart: None,
        }));
    }
    groups.retain_mut(|group| match spans.holding(group) {
        Some(number) if traits[number].is_some() => false,
        Some(_) => {
            group.removable = 0;
            true
        }
        None => true,
    });
    groups.extend(traits.into_iter().flatten());
}

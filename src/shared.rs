//! Prices a function group whose copies differ in structure by the runs of statements that all of
//! them have, so nothing it counts needs a flag or a branch to merge.

use crate::component::{Files, align};
use crate::matching::{Group, Kind, Member, Tier, group, new_function_lines};
use crate::unit::{Parsed, Statement};
use std::collections::{HashMap, HashSet};

const MOST_PASSED: usize = 3;
const MOST_HANDED_BACK: usize = 1;

/// The top-level statements of each function, by the file it is in and where it is.
type Bodies<'a> = HashMap<(&'a str, (usize, usize)), &'a [Statement]>;

fn bodies<'a>(code: &'a Parsed, files: &'a [String]) -> Bodies<'a> {
    let blocks: HashMap<(usize, usize), &[Statement]> = code
        .blocks
        .iter()
        .map(|block| ((block.file, block.start), block.statements.as_slice()))
        .collect();
    code.functions
        .iter()
        .filter_map(|function| {
            let body = blocks.get(&(function.file, function.body))?;
            Some(((files[function.file].as_str(), function.bytes), *body))
        })
        .collect()
}

/// The stretches of the first copy's statements that every copy has in the same order with nothing
/// between them, each as where it starts in every copy and how many statements it has.
fn runs(copies: &[&[Statement]]) -> Vec<(Vec<usize>, usize)> {
    let first = copies[0];
    let mut places = vec![Vec::new(); first.len()];
    for copy in copies {
        for (at, other) in align(first.len(), copy.len(), |at, other| {
            first[at].shape == copy[other].shape
        }) {
            places[at].push(other);
        }
    }
    let shared: Vec<(usize, &Vec<usize>)> = places
        .iter()
        .enumerate()
        .filter(|(_, place)| place.len() == copies.len())
        .collect();
    shared
        .chunk_by(|a, b| a.0 + 1 == b.0 && a.1.iter().zip(b.1).all(|(a, b)| a + 1 == *b))
        .map(|run| (run[0].1.clone(), run.len()))
        .collect()
}

/// The lines taken out by moving one run into a new function, or nothing if the copies differ in
/// too many values or the function would have too much to hand back.
fn saving(
    functions: &[Member],
    run: &[&[Statement]],
    sources: &mut Files,
) -> Option<(Member, usize)> {
    let parts: Vec<Member> = functions
        .iter()
        .zip(run)
        .map(|(function, statements)| {
            let (first, last) = (&statements[0], &statements[statements.len() - 1]);
            Member {
                start: first.lines.0,
                end: last.lines.1,
                bytes: (first.bytes.0, last.bytes.1),
                ..function.clone()
            }
        })
        .collect();
    let remains = new_function_lines(run[0], parts.len());
    let priced = group(Kind::Statements, Tier::Exact, 1.0, 0.0, remains, parts);
    if priced.removable == 0 {
        return None;
    }
    let passed: HashSet<Vec<String>> = sources
        .differing(&priced.members, false)
        .into_iter()
        .collect();
    let handed_back = functions
        .iter()
        .zip(&priced.members)
        .any(|(function, part)| sources.handed_back(function, part) > MOST_HANDED_BACK);
    if passed.len() > MOST_PASSED || handed_back {
        return None;
    }
    Some((priced.members[0].clone(), priced.removable))
}

pub fn price(groups: &mut [Group], code: &Parsed, files: &[String], sources: &mut Files) {
    let bodies = bodies(code, files);
    let differs = |group: &&mut Group| group.kind == Kind::Functions && group.similarity < 1.0;
    for group in groups.iter_mut().filter(differs) {
        let copies: Option<Vec<&[Statement]>> = group
            .members
            .iter()
            .map(|member| bodies.get(&(member.path.as_str(), member.bytes)).copied())
            .collect();
        let Some(copies) = copies else {
            continue;
        };
        let mut lines = Vec::new();
        group.removable = 0;
        for (starts, length) in runs(&copies) {
            let run: Vec<&[Statement]> = copies
                .iter()
                .zip(starts)
                .map(|(copy, start)| &copy[start..start + length])
                .collect();
            if let Some((first, saved)) = saving(&group.members, &run, sources) {
                lines.push(format!("{}-{}", first.start, first.end));
                group.removable += saved;
            }
        }
        if !lines.is_empty() {
            group.differs = format!("same lines {} of the first copy", lines.join(", "));
        }
    }
}

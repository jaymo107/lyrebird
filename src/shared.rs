//! Prices a function group whose copies differ in structure by the runs of statements that all of
//! them have, so nothing it counts needs a flag or a branch to merge.

use crate::component::{Files, align};
use crate::matching::{Group, Kind, Member, new_function_lines, saved_lines};
use crate::unit::{Parsed, Statement};
use std::collections::{HashMap, HashSet};

const MOST_PASSED: usize = 3;
const MOST_HANDED_BACK: usize = 1;

/// The top-level statements of each function, by the file it is in and where it is.
pub type Bodies<'a> = HashMap<(&'a str, (usize, usize)), &'a [Statement]>;

pub fn bodies<'a>(code: &'a Parsed, files: &'a [String]) -> Bodies<'a> {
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
            first[at].loose == copy[other].loose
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

/// The pieces of a run between the statements that line up only with their list items left out,
/// each as where it starts and how many statements it has. Empty when every statement is the same.
fn strict_runs(run: &[&[Statement]]) -> Vec<(usize, usize)> {
    let same = |at: usize| run.iter().all(|copy| copy[at].shape == run[0][at].shape);
    if (0..run[0].len()).all(same) {
        return Vec::new();
    }
    let kept: Vec<usize> = (0..run[0].len()).filter(|&at| same(at)).collect();
    kept.chunk_by(|a, b| a + 1 == *b)
        .map(|piece| (piece[0], piece.len()))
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
    let mut lengths: Vec<usize> = parts.iter().map(|part| part.end - part.start + 1).collect();
    let lined_up = run
        .iter()
        .any(|copy| copy.iter().zip(run[0]).any(|(a, b)| a.shape != b.shape));
    let mut passed = 0;
    if lined_up {
        let (values, kept) = sources.lined_up(&parts);
        passed = values;
        for (length, kept) in lengths.iter_mut().zip(kept) {
            *length = length.saturating_sub(kept);
        }
    }
    let saved = saved_lines(&lengths, 1.0, new_function_lines(run[0], parts.len()));
    if saved == 0 {
        return None;
    }
    if !lined_up {
        let values: HashSet<Vec<String>> = sources.differing(&parts, false).into_iter().collect();
        passed = values.len();
    }
    let handed_back = functions
        .iter()
        .zip(&parts)
        .any(|(function, part)| sources.handed_back(function, part) > MOST_HANDED_BACK);
    if passed > MOST_PASSED || handed_back {
        return None;
    }
    Some((parts[0].clone(), saved))
}

/// Replaces a structure-differs function group's saving with what its shared runs take out.
pub fn price(group: &mut Group, bodies: &Bodies, sources: &mut Files) {
    // A group that saves nothing already stays so: it may have been priced as a trait.
    if group.kind != Kind::Functions || group.similarity >= 1.0 || group.removable == 0 {
        return;
    }
    let copies: Option<Vec<&[Statement]>> = group
        .members
        .iter()
        .map(|member| bodies.get(&(member.path.as_str(), member.bytes)).copied())
        .collect();
    let Some(copies) = copies else {
        return;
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
            continue;
        }
        for (start, length) in strict_runs(&run) {
            let piece: Vec<&[Statement]> = run
                .iter()
                .map(|copy| &copy[start..start + length])
                .collect();
            if let Some((first, saved)) = saving(&group.members, &piece, sources) {
                lines.push(format!("{}-{}", first.start, first.end));
                group.removable += saved;
            }
        }
    }
    if !lines.is_empty() {
        group.differs = format!("same lines {} of the first copy", lines.join(", "));
    }
}

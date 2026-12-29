//! `unused`'s second list: parameters that every call in the repository fills the same way.

use super::{Candidate, Declaring, built_with_a_prefix, built_with_an_ending, item, key};
use crate::language::{self, parameters::Parameter};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Serialize)]
pub struct SameValue {
    pub path: String,
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub parameter: String,
    /// `None` where no call passes it.
    pub value: Option<String>,
    pub calls: usize,
    #[serde(skip)]
    position: usize,
}

/// Two calls that pass the same value are more often a coincidence than a fixed choice.
const ALWAYS_AT_LEAST: usize = 3;

/// A parameter name that this many functions leave unused or fixed is a convention of the project
/// (a transaction handle passed along, a clock): taking it out of one function breaks the pattern.
const CONVENTION_AT_LEAST: usize = 4;

/// What every call passes in a position, if they all agree: `Some(None)` is nothing at all.
fn agreed(calls: &language::Calls, at: usize, parameter: &Parameter) -> Option<Option<String>> {
    let position = calls.positions.get(at);
    let given = position.map_or(0, |position| position.given);
    if given == 0 {
        return parameter.default.then_some(None);
    }
    let position = position.filter(|position| {
        given == calls.count && calls.count >= ALWAYS_AT_LEAST && !position.varies
    })?;
    position.value.clone().map(Some)
}

/// `counts` is how often each name is written anywhere. A function is only checked when every
/// mention of it is a call that was read (or an import), so no caller passes anything unseen.
pub fn same_values(
    declaring: &Declaring,
    counts: &HashMap<String, usize>,
    written: impl Fn(&str) -> bool,
    mut excused: impl FnMut(&Candidate) -> bool,
) -> Vec<SameValue> {
    let mut declared = declaring.bodiless.clone();
    for located in &declaring.signatures {
        *declared.entry(key(&located.signature.name)).or_default() += 1;
    }
    let candidates: HashMap<(&str, &str), &Candidate> = declaring
        .candidates
        .iter()
        .map(|found| {
            (
                (found.repo_path.as_str(), found.function.name.as_str()),
                found,
            )
        })
        .collect();
    let mut found = Vec::new();
    for located in &declaring.signatures {
        let signature = &located.signature;
        let name = key(&signature.name);
        let candidate = candidates
            .get(&(located.repo_path.as_str(), signature.name.as_str()))
            .copied();
        let calls = declaring.calls.get(&name);
        let specified = declaring.specified.get(&name).copied().unwrap_or(0);
        let skipped = declared[&name] != 1
            || located.dynamic
            || located.every_function && candidate.is_none()
            || language::may_be_called_from_outside(&located.repo_path)
            || built_with_a_prefix(&signature.name, &declaring.prefixes)
            || built_with_an_ending(&signature.name, &declaring.endings, &written)
            || candidate.is_some_and(&mut excused);
        let Some(calls) = calls.filter(|calls| {
            !skipped
                && calls.count >= 2
                && !calls.unreadable
                && calls.positions.len() <= signature.parameters.len()
                && counts.get(&name) == Some(&(1 + calls.count + specified))
        }) else {
            continue;
        };
        let name = match candidate {
            Some(candidate) => item(candidate, &declaring.classes).name,
            None => signature.name.clone(),
        };
        for (position, parameter) in signature.parameters.iter().enumerate() {
            let Some(parameter) = parameter else { continue };
            let Some(value) = agreed(calls, position, parameter) else {
                continue;
            };
            found.push(SameValue {
                path: located.path.clone(),
                name: name.clone(),
                start: signature.lines.0,
                end: signature.lines.1,
                parameter: parameter.name.clone(),
                value,
                calls: calls.count,
                position,
            });
        }
    }
    let mut shared: HashMap<String, usize> = HashMap::new();
    for hit in &found {
        *shared.entry(key(&hit.parameter)).or_default() += 1;
    }
    found.retain(|hit| shared[&key(&hit.parameter)] < CONVENTION_AT_LEAST);
    found.sort_by(|a, b| {
        b.calls
            .cmp(&a.calls)
            .then_with(|| (&a.path, a.start, a.position).cmp(&(&b.path, b.start, b.position)))
    });
    found
}

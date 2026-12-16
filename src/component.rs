use crate::language::{self, Language};
use crate::matching::{Group, Kind, Match, Member, Tier};
use crate::unit;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

const NEW_COMPONENT_LINES: usize = 5;
const IMPORT_LINES: usize = 1;
const PROPS_ON_ONE_LINE: usize = 2;

pub struct Markup<'a> {
    root: &'a Path,
    languages: &'a [Language],
    leaves: HashMap<String, Vec<(usize, String)>>,
}

impl<'a> Markup<'a> {
    pub fn new(root: &'a Path, languages: &'a [Language]) -> Self {
        Markup {
            root,
            languages,
            leaves: HashMap::new(),
        }
    }

    fn leaves(&mut self, member: &Member) -> &[(usize, String)] {
        let (root, languages) = (self.root, self.languages);
        let all = self.leaves.entry(member.path.clone()).or_insert_with(|| {
            let source = std::fs::read(root.join(&member.path)).unwrap_or_default();
            language::for_path(languages, Path::new(&member.path))
                .filter(|language| language.markup)
                .flat_map(|language| unit::leaves(language, &source, (0, source.len())))
                .collect()
        });
        let from = all.partition_point(|leaf| leaf.0 < member.bytes.0);
        let to = all.partition_point(|leaf| leaf.0 < member.bytes.1);
        &all[from..to]
    }

    /// The sets of words that differ between copies with the same structure. A name that differs in
    /// ten places is one set, because a component takes it as one prop.
    pub fn differing(&mut self, members: &[Member]) -> Vec<Vec<String>> {
        let copies: Vec<Vec<String>> = members
            .iter()
            .map(|member| {
                self.leaves(member)
                    .iter()
                    .map(|leaf| leaf.1.clone())
                    .collect()
            })
            .collect();
        let mut found: Vec<Vec<String>> = Vec::new();
        let width = copies.iter().map(Vec::len).min().unwrap_or(0);
        for position in 0..width {
            let values: Vec<&str> = copies.iter().map(|copy| copy[position].as_str()).collect();
            if values.iter().all(|value| *value == values[0]) {
                continue;
            }
            let words: Vec<Vec<&str>> = values.iter().map(|v| unit::words(v).collect()).collect();
            if words.iter().any(|other| other.len() != words[0].len()) {
                found.push(values.iter().map(|v| v.to_string()).collect());
                continue;
            }
            for place in 0..words[0].len() {
                let set: Vec<String> = words.iter().map(|copy| copy[place].to_string()).collect();
                if set.iter().any(|word| *word != set[0]) {
                    found.push(set);
                }
            }
        }
        let mut seen = HashSet::new();
        found.retain(|set| seen.insert(set.clone()));
        found
    }

    pub fn worth_merging(&mut self, member: &Member, matches: &[(Member, Match)]) -> bool {
        let lines = |member: &Member| member.end - member.start + 1;
        let shared: f64 = matches
            .iter()
            .map(|(other, found)| lines(member).min(lines(other)) as f64 * found.score)
            .sum();
        let mut group = Group {
            kind: Kind::Elements,
            tier: Tier::Similar,
            evidence: 0.0,
            similarity: matches.iter().map(|m| m.1.score).fold(1.0, f64::min),
            lines: lines(member),
            removable: shared.round() as usize,
            differs: String::new(),
            members: std::iter::once(member)
                .chain(matches.iter().map(|m| &m.0))
                .cloned()
                .collect(),
        };
        self.price(&mut group);
        group.removable > 0
    }

    pub fn price(&mut self, group: &mut Group) {
        let copies = group.members.len();
        let files: BTreeSet<&str> = group.members.iter().map(|m| m.path.as_str()).collect();
        let files = files.len();
        let props = if group.similarity < 1.0 {
            PROPS_ON_ONE_LINE + 1
        } else {
            self.differing(&group.members).len()
        };
        let tag = if props <= PROPS_ON_ONE_LINE {
            1
        } else {
            props + 2
        };
        let cost = NEW_COMPONENT_LINES + props + files * IMPORT_LINES + copies * tag;
        group.removable = group.removable.saturating_sub(cost);
    }
}

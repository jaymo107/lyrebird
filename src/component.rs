use crate::in_parallel;
use crate::language::{self, Import, Language};
use crate::matching::{Group, Kind, Match, Member, Tier};
use crate::unit::{self, Leaf};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

// <template>, </template>, a blank line, <script> and </script>.
const FILE_LINES: usize = 5;
// defineProps<{ and }>();
const PROPS_LINES: usize = 2;
const IMPORT_LINES: usize = 1;
const PROPS_ON_ONE_LINE: usize = 2;
// Of 25 listed groups below this, read by hand in eight projects, none was worth merging.
pub const LEAST_SAVING: usize = 5;
const SHORTEST_STRETCH: usize = 8;
const ALIGNED_AT_MOST: usize = 4_000_000;

struct File {
    source: Vec<u8>,
    tokens: unit::Placed,
    imports: Vec<Import>,
    leaves: Vec<Leaf>,
}

/// A tag or attribute name with the value or text that follows it.
type Part<'a> = (&'a str, &'a str);

/// The files groups were found in, read again to describe and price them.
pub struct Files<'a> {
    root: &'a Path,
    languages: &'a [Language],
    files: [HashMap<String, File>; 2],
}

impl<'a> Files<'a> {
    pub fn new(root: &'a Path, languages: &'a [Language]) -> Self {
        Files {
            root,
            languages,
            files: Default::default(),
        }
    }

    fn language(&self, path: &str, markup: bool) -> &'a Language {
        language::for_path(self.languages, Path::new(path))
            .find(|language| language.markup == markup)
            .expect("a group comes from one of the languages of its files")
    }

    fn read(&self, path: &str, markup: bool) -> File {
        let source = std::fs::read(self.root.join(path)).unwrap_or_default();
        let language = self.language(path, markup);
        let (leaves, tokens) = unit::leaves(language, &source);
        File {
            leaves,
            tokens,
            imports: (language.imports)(&String::from_utf8_lossy(&source)),
            source,
        }
    }

    fn load(&mut self, members: &[Member], markup: bool) {
        for member in members {
            if !self.files[usize::from(markup)].contains_key(&member.path) {
                let file = self.read(&member.path, markup);
                self.files[usize::from(markup)].insert(member.path.clone(), file);
            }
        }
    }

    /// `load` for every group at once, on several threads.
    pub fn load_all(&mut self, groups: &[Group]) {
        let mut wanted: Vec<(bool, &str)> = groups
            .iter()
            .flat_map(|group| match group.kind {
                Kind::Components => group.parts.iter().collect(),
                _ => vec![group],
            })
            .flat_map(|group| {
                let markup = group.kind.is_markup();
                group
                    .members
                    .iter()
                    .map(move |member| (markup, member.path.as_str()))
            })
            .filter(|&(markup, path)| !self.files[usize::from(markup)].contains_key(path))
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        let read = in_parallel(&wanted, |_, &(markup, path)| self.read(path, markup));
        for (&(markup, path), file) in wanted.iter().zip(read) {
            self.files[usize::from(markup)].insert(path.to_string(), file);
        }
    }

    fn leaves(&self, member: &Member, markup: bool) -> &[Leaf] {
        let leaves = &self.files[usize::from(markup)][&member.path].leaves;
        let from = leaves.partition_point(|leaf| leaf.start < member.bytes.0);
        let to = leaves.partition_point(|leaf| leaf.start < member.bytes.1);
        &leaves[from..to]
    }

    fn parts(&self, member: &Member) -> Vec<Part<'_>> {
        let mut parts: Vec<Part> = Vec::new();
        for leaf in self.leaves(member, true) {
            match parts.last_mut() {
                Some(last) if !leaf.fixed && last.1.is_empty() => last.1 = &leaf.text,
                _ if leaf.fixed => parts.push((&leaf.text, "")),
                _ => parts.push(("", &leaf.text)),
            }
        }
        parts
    }

    /// A hash of a member's tokens, which comments and layout are no part of.
    pub fn fingerprint(&mut self, member: &Member, markup: bool) -> u64 {
        self.load(std::slice::from_ref(member), markup);
        let tokens = &self.files[usize::from(markup)][&member.path].tokens;
        let from = tokens.partition_point(|token| token.0 < member.bytes.0);
        let to = tokens.partition_point(|token| token.0 < member.bytes.1);
        unit::fold(unit::SEED, tokens[from..to].iter().map(|token| token.1))
    }

    /// The variables a run of a function's statements gives a value that the rest of the function
    /// reads, which a new function for the run would have to hand back.
    pub fn handed_back(&mut self, function: &Member, run: &Member) -> usize {
        self.load(std::slice::from_ref(function), false);
        let later = Member {
            bytes: (run.bytes.1, function.bytes.1),
            ..function.clone()
        };
        let later = self.leaves(&later, false);
        // A string can name a variable too: inside it, or without the `$`, as `compact` takes it.
        let read = |name: &str| {
            let mut mentions = later.iter().filter(|leaf| leaf.mentions);
            mentions.any(|leaf| {
                leaf.text.trim_matches(['\'', '"']) == name.trim_start_matches('$')
                    || unit::words(&leaf.text).any(|word| word == name)
            })
        };
        let written: HashSet<&str> = self
            .leaves(run, false)
            .iter()
            .filter(|leaf| leaf.written)
            .map(|leaf| leaf.text.as_str())
            .collect();
        written.into_iter().filter(|name| read(name)).count()
    }

    /// The sets of words that differ between copies. A name that differs in ten places is one set,
    /// because a component takes it as one prop.
    pub fn differing(&mut self, members: &[Member], markup: bool) -> Vec<Vec<String>> {
        self.load(members, markup);
        if markup {
            let copies: Vec<Vec<Part>> = members.iter().map(|member| self.parts(member)).collect();
            return differing(&copies[0], &copies, &pairs_in_order(&copies));
        }
        let copies: Vec<&[Leaf]> = members
            .iter()
            .map(|member| self.leaves(member, false))
            .collect();
        let width = copies.iter().map(|copy| copy.len()).min().unwrap_or(0);
        (0..width)
            .filter(|&at| {
                copies
                    .iter()
                    .any(|copy| copy[at].text != copies[0][at].text)
            })
            .map(|at| copies.iter().map(|copy| copy[at].text.clone()).collect())
            .collect()
    }

    /// For copies whose statements differ in literal list items: how many different values would be
    /// passed in, and for each copy how many lines hold only things the caller keeps.
    pub fn lined_up(&mut self, members: &[Member]) -> (usize, Vec<usize>) {
        self.load(members, false);
        let copies: Vec<&[Leaf]> = members
            .iter()
            .map(|member| self.leaves(member, false))
            .collect();
        let first = copies[0];
        let mut matched: Vec<Vec<bool>> =
            copies.iter().map(|copy| vec![false; copy.len()]).collect();
        matched[0] = vec![true; first.len()];
        let mut passed: HashSet<(String, String)> = HashSet::new();
        for (at, copy) in copies.iter().enumerate().skip(1) {
            let pairs = align(first.len(), copy.len(), |a, b| {
                first[a].text == copy[b].text
            });
            let mut from = (0, 0);
            let mut first_matched = vec![false; first.len()];
            for &(a, b) in pairs.iter().chain([&(first.len(), copy.len())]) {
                if a > from.0 || b > from.1 {
                    passed.insert((joined(&first[from.0..a]), joined(&copy[from.1..b])));
                }
                from = (a + 1, b + 1);
                if b < copy.len() {
                    matched[at][b] = true;
                    first_matched[a] = true;
                }
            }
            for (kept, now) in matched[0].iter_mut().zip(first_matched) {
                *kept &= now;
            }
        }
        let only = members
            .iter()
            .zip(copies.iter().zip(&matched))
            .map(|(member, (copy, matched))| {
                let source = &self.files[0][&member.path].source;
                let (mut kept, mut loose) = (HashSet::new(), HashSet::new());
                let (mut line, mut read) = (0, 0);
                for (leaf, matched) in copy.iter().zip(matched) {
                    line += source[read..leaf.start]
                        .iter()
                        .filter(|&&b| b == b'\n')
                        .count();
                    read = leaf.start;
                    if *matched {
                        kept.insert(line);
                    } else {
                        loose.insert(line);
                    }
                }
                loose.difference(&kept).count()
            })
            .collect();
        (passed.len(), only)
    }

    pub fn worth_merging(&mut self, member: &Member, matches: &[(Member, Match)]) -> bool {
        let lines = |member: &Member| member.end - member.start + 1;
        let mut group = Group {
            id: String::new(),
            dismissed: false,
            kind: Kind::Elements,
            tier: Tier::Similar,
            evidence: 0.0,
            similarity: matches.iter().map(|m| m.1.score).fold(1.0, f64::min),
            lines: lines(member),
            removable: 0,
            differs: String::new(),
            members: std::iter::once(member)
                .chain(matches.iter().map(|m| &m.0))
                .cloned()
                .collect(),
            parts: Vec::new(),
            trait_classes: None,
            apart: None,
        };
        self.price(&mut group);
        group.removable > 0
    }

    /// Takes what a merge leaves behind off the lines in a group: the new component, its props, and
    /// an import and a tag wherever it is used.
    pub fn price(&mut self, group: &mut Group) {
        let members = &group.members;
        self.load(members, true);
        let lines = |member: &Member| member.end - member.start + 1;
        let longest = (0..members.len())
            .max_by_key(|&at| (lines(&members[at]), std::cmp::Reverse(at)))
            .expect("a group has members");
        let copies: Vec<Vec<Part>> = members.iter().map(|member| self.parts(member)).collect();
        let base = &copies[longest];
        let aligned: Vec<Vec<(usize, usize)>> =
            copies.iter().map(|copy| align_names(base, copy)).collect();
        let repeated: f64 = (0..members.len())
            .filter(|&at| at != longest)
            .map(|at| {
                let shared = in_stretches(&aligned[at], copies[at].len()) as f64
                    / copies[at].len().max(1) as f64;
                lines(&members[at]) as f64 * shared
            })
            .sum();
        let member = &members[longest];
        let file = &self.files[1][&member.path];
        let markup = file.source.get(member.bytes.0..member.bytes.1);
        let markup = String::from_utf8_lossy(markup.unwrap_or_default());
        let reads = (self.language(&member.path, true).reads)(&markup, &file.imports);
        let passed = differing(base, &copies, &aligned)
            .iter()
            .filter(|set| {
                !reads.state.contains(&set[longest]) && !reads.locals.contains(&set[longest])
            })
            .count();
        let props = reads.state.len() + passed;
        let files = group.files().len();
        let component = match props {
            0 => FILE_LINES - 3,
            _ => FILE_LINES + PROPS_LINES + props,
        };
        let tag = match props <= PROPS_ON_ONE_LINE {
            true => 1,
            false => props + 2,
        };
        let cost = component + files * IMPORT_LINES + copies.len() * tag;
        let moved = reads.own_imports * (files - 1);
        let net = (repeated.round() as usize + moved).saturating_sub(cost);
        let saving = (net as f64 * group.similarity).round() as usize;
        group.removable = if saving < LEAST_SAVING { 0 } else { saving };
    }
}

/// Groups in the template and the script of the same files are one component, not several findings.
pub fn combine(groups: Vec<Group>) -> Vec<Group> {
    let files = |group: &Group| -> Vec<String> {
        let saves = group.tier != Tier::Related && group.removable > 0;
        let files = group.files().into_iter().filter(|_| saves);
        files.map(str::to_string).collect()
    };
    let mut halves: HashMap<Vec<String>, [bool; 2]> = HashMap::new();
    for group in &groups {
        halves.entry(files(group)).or_default()[usize::from(group.kind.is_markup())] = true;
    }
    let (together, mut combined): (Vec<Group>, Vec<Group>) = groups
        .into_iter()
        .partition(|group| files(group).len() > 1 && halves[&files(group)] == [true, true]);
    let mut by_files: BTreeMap<Vec<String>, Vec<Group>> = BTreeMap::new();
    for group in together {
        by_files.entry(files(&group)).or_default().push(group);
    }
    combined.extend(by_files.into_values().map(component));
    combined
}

fn component(ranked: Vec<Group>) -> Group {
    let mut parts: Vec<Group> = Vec::new();
    for group in ranked {
        let mut others = parts.iter().flat_map(|part| &part.members);
        let repeats = |other: &Member| {
            let mut members = group.members.iter();
            members.any(|member| member.contains(other) || other.contains(member))
        };
        if !others.any(repeats) {
            parts.push(group);
        }
    }
    let mut members: Vec<Member> = parts.iter().flat_map(|part| part.members.clone()).collect();
    members.sort_by(|a, b| (&a.path, a.start).cmp(&(&b.path, b.start)));
    let exact = parts.iter().all(|part| part.tier == Tier::Exact);
    let apart = parts.iter().all(|part| part.apart.is_some());
    Group {
        id: String::new(),
        dismissed: false,
        kind: Kind::Components,
        tier: if exact { Tier::Exact } else { Tier::Similar },
        evidence: parts
            .iter()
            .map(|part| part.evidence)
            .fold(f64::MAX, f64::min),
        similarity: parts.iter().map(|part| part.similarity).fold(1.0, f64::min),
        lines: parts.iter().map(|part| part.lines).sum(),
        removable: parts.iter().map(|part| part.removable).sum(),
        differs: String::new(),
        members,
        apart: parts.first().and_then(|part| part.apart).filter(|_| apart),
        parts,
        trait_classes: None,
    }
}

/// Common tags line up by chance, so only stretches of neighbours count as shared.
fn in_stretches(pairs: &[(usize, usize)], parts: usize) -> usize {
    pairs
        .chunk_by(|a, b| a.0 + 1 == b.0 && a.1 + 1 == b.1)
        .map(<[_]>::len)
        .filter(|length| *length >= SHORTEST_STRETCH.min(parts))
        .sum()
}

fn pairs_in_order(copies: &[Vec<Part>]) -> Vec<Vec<(usize, usize)>> {
    copies
        .iter()
        .map(|copy| align_names(&copies[0], copy))
        .collect()
}

fn joined(leaves: &[Leaf]) -> String {
    let texts: Vec<&str> = leaves.iter().map(|leaf| leaf.text.as_str()).collect();
    texts.join(" ")
}

/// The longest run of tag and attribute names two copies share in order, as pairs of positions.
fn align_names(base: &[Part], copy: &[Part]) -> Vec<(usize, usize)> {
    align(base.len(), copy.len(), |at, other| {
        base[at].0 == copy[other].0
    })
}

/// The longest run of things two sequences share in order, as pairs of positions.
pub fn align(base: usize, copy: usize, same: impl Fn(usize, usize) -> bool) -> Vec<(usize, usize)> {
    let shortest = base.min(copy);
    let start = (0..shortest).take_while(|&at| same(at, at)).count();
    let end = (0..shortest - start)
        .take_while(|&back| same(base - 1 - back, copy - 1 - back))
        .count();
    let (rows, columns) = (base - start - end, copy - start - end);
    let mut pairs: Vec<(usize, usize)> = (0..start).map(|at| (at, at)).collect();
    if rows * columns <= ALIGNED_AT_MOST {
        let width = columns + 1;
        let mut longest = vec![0u32; (rows + 1) * width];
        for row in (0..rows).rev() {
            for column in (0..columns).rev() {
                longest[row * width + column] = if same(start + row, start + column) {
                    longest[(row + 1) * width + column + 1] + 1
                } else {
                    longest[(row + 1) * width + column].max(longest[row * width + column + 1])
                };
            }
        }
        let (mut row, mut column) = (0, 0);
        while row < rows && column < columns {
            if same(start + row, start + column) {
                pairs.push((start + row, start + column));
                (row, column) = (row + 1, column + 1);
            } else if longest[(row + 1) * width + column] >= longest[row * width + column + 1] {
                row += 1;
            } else {
                column += 1;
            }
        }
    }
    pairs.extend(
        (0..end)
            .rev()
            .map(|back| (base - 1 - back, copy - 1 - back)),
    );
    pairs
}

fn differing(
    base: &[Part],
    copies: &[Vec<Part>],
    aligned: &[Vec<(usize, usize)>],
) -> Vec<Vec<String>> {
    let mut values: Vec<Vec<&str>> = base.iter().map(|part| vec![part.1; copies.len()]).collect();
    for (at, pairs) in aligned.iter().enumerate() {
        for &(mine, theirs) in pairs {
            values[mine][at] = copies[at][theirs].1;
        }
    }
    let mut found: Vec<Vec<String>> = Vec::new();
    for values in values {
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

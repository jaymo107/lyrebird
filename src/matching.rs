use crate::unit::{Block, Branches, Function, Returns, Statement, fold};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

const RUN_LENGTHS: [usize; 2] = [8, 5];
const MIN_EVIDENCE_RUNS: f64 = 15.0;
const SIMILAR: f64 = 0.5;
const CONTAINED: f64 = 0.7;
const RELATED: f64 = 0.3;
const RELATED_CONTAINED: f64 = 0.5;
const COMMON_RUN: usize = 100;
const SAME_NAMES_TOKENS: usize = 20;
const SAME_NAMES_COPIES: usize = 3;
const SAME_SHAPE_TOKENS: usize = 50;
const SAME_SHAPE_COPIES: usize = 2;
const LONGEST_RUN: usize = 10;
const NEW_FUNCTION_LINES: usize = 4;
const CALL_LINES: usize = 1;
const CHECKED_CALL_LINES: usize = 5;
const FUNCTION_REMAINS_LINES: usize = 3;
const SMALL_COPY_LINES: usize = 3;
const LOOKUP_LINES: usize = 3;
// A lookup that saves less is a switch that reads as well as the map (measured on public projects).
const LEAST_LOOKUP_SAVING: usize = 3;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Functions,
    Statements,
    Elements,
    Siblings,
    Components,
    Branches,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Functions => "functions",
            Kind::Statements => "statements",
            Kind::Elements => "elements",
            Kind::Siblings => "siblings",
            Kind::Components => "components",
            Kind::Branches => "branches",
        }
    }

    pub fn is_markup(self) -> bool {
        matches!(self, Kind::Elements | Kind::Siblings)
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, PartialOrd, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    Exact,
    Similar,
    Related,
}

impl Tier {
    pub fn next(self) -> Option<Tier> {
        match self {
            Tier::Exact => Some(Tier::Similar),
            Tier::Similar => Some(Tier::Related),
            Tier::Related => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Tier::Exact => "exact",
            Tier::Similar => "similar",
            Tier::Related => "related",
        }
    }
}

/// Why a group is not one to merge, however alike its copies are.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Apart {
    Generated,
    Migration,
    Declarations,
}

impl Apart {
    pub fn name(self) -> &'static str {
        match self {
            Apart::Generated => "generated",
            Apart::Migration => "migration",
            Apart::Declarations => "declarations",
        }
    }
}

/// A group is kept apart when every copy is in a file that is. One hand-written copy keeps it listed.
pub fn set_apart(groups: &mut [Group], files: &HashMap<String, Apart>) {
    for group in groups.iter_mut().filter(|group| group.apart.is_none()) {
        let mut reasons = group.members.iter().map(|m| files.get(&m.path).copied());
        let first = reasons.next().flatten();
        group.apart = first.filter(|_| reasons.all(|reason| reason.is_some()));
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Member {
    pub path: String,
    pub start: usize,
    pub end: usize,
    pub name: String,
    #[serde(skip)]
    pub bytes: (usize, usize),
    /// Nothing in the repository refers to the function this member is part of.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unused: bool,
}

impl Member {
    pub fn contains(&self, other: &Member) -> bool {
        self.path == other.path && self.start <= other.start && other.end <= self.end
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Group {
    /// Stays the same until the code of a copy changes. Set when the group is described.
    #[serde(default)]
    pub id: String,
    #[serde(skip)]
    pub dismissed: bool,
    pub kind: Kind,
    pub tier: Tier,
    pub evidence: f64,
    pub similarity: f64,
    pub lines: usize,
    pub removable: usize,
    #[serde(default)]
    pub differs: String,
    pub members: Vec<Member>,
    /// How many classes would use the trait, for identical methods that should move into one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trait_classes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apart: Option<Apart>,
    /// The template and script groups a component was put together from.
    #[serde(skip)]
    pub parts: Vec<Group>,
}

impl Group {
    pub fn worth_listing(&self) -> bool {
        self.apart.is_none() && self.saves_lines()
    }

    /// A run of statements that saves under a few lines per copy, and still touches every copy.
    pub fn small_repeat(&self) -> bool {
        self.kind == Kind::Statements && self.removable < SMALL_COPY_LINES * self.members.len()
    }

    pub fn saves_lines(&self) -> bool {
        self.tier == Tier::Related || self.removable > 0
    }

    pub fn files(&self) -> BTreeSet<&str> {
        self.members.iter().map(|m| m.path.as_str()).collect()
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Relation {
    Similar,
    Contained,
}

#[derive(Clone, Copy)]
pub struct Match {
    pub tier: Tier,
    pub relation: Relation,
    pub score: f64,
    pub evidence: f64,
}

impl Match {
    pub fn label(&self) -> &'static str {
        match (self.tier, self.relation) {
            (Tier::Exact, _) => "exact",
            (Tier::Similar, Relation::Similar) => "similar",
            (Tier::Similar, Relation::Contained) => "contained",
            (Tier::Related, Relation::Similar) => "related",
            (Tier::Related, Relation::Contained) => "related-contained",
        }
    }
}

struct Profile {
    runs: [Vec<(usize, f64)>; 2],
    totals: [f64; 2],
    single_statement: bool,
    same_values: bool,
    tokens: usize,
}

pub struct Matcher<'a> {
    pub kind: Kind,
    functions: &'a [Function],
    files: &'a [String],
    classes: Vec<Vec<usize>>,
    class_of: Vec<usize>,
    nested: HashSet<(usize, usize)>,
    profiles: Vec<Profile>,
    weights: [Vec<f64>; 2],
    postings: [Vec<Vec<usize>>; 2],
    floor: f64,
}

fn run_ids(tokens: &[u64], length: usize, interner: &mut HashMap<u64, usize>) -> Vec<(usize, f64)> {
    let mut counts: HashMap<usize, f64> = HashMap::new();
    for window in tokens.windows(length) {
        let next = interner.len();
        let id = *interner
            .entry(fold(0, window.iter().copied()))
            .or_insert(next);
        *counts.entry(id).or_default() += 1.0;
    }
    let mut runs: Vec<_> = counts.into_iter().collect();
    runs.sort_unstable_by_key(|run| run.0);
    runs
}

fn nested_classes(functions: &[Function], class_of: &[usize]) -> HashSet<(usize, usize)> {
    let mut nested = HashSet::new();
    let mut around: Vec<usize> = Vec::new();
    for (index, function) in functions.iter().enumerate() {
        around.retain(|&outer| {
            functions[outer].file == function.file && function.bytes.0 < functions[outer].bytes.1
        });
        nested.extend(around.iter().map(|&o| (class_of[o], class_of[index])));
        around.push(index);
    }
    nested
}

impl<'a> Matcher<'a> {
    pub fn new(kind: Kind, functions: &'a [Function], files: &'a [String]) -> Self {
        let mut classes: Vec<Vec<usize>> = Vec::new();
        let mut class_of = Vec::new();
        let mut by_key = HashMap::new();
        for (index, function) in functions.iter().enumerate() {
            let names_key = if function.single_statement {
                fold(0, function.names.iter().copied())
            } else {
                0
            };
            let key = (fold(0, function.shape.iter().copied()), names_key);
            let class = *by_key.entry(key).or_insert_with(|| {
                classes.push(Vec::new());
                classes.len() - 1
            });
            classes[class].push(index);
            class_of.push(class);
        }
        let mut interners = [HashMap::new(), HashMap::new()];
        let mut profiles = Vec::new();
        let mut frequency: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
        let mut spread: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
        for members in &classes {
            let function = &functions[members[0]];
            let tokens = [&function.shape, &function.names];
            let runs =
                [0, 1].map(|view| run_ids(tokens[view], RUN_LENGTHS[view], &mut interners[view]));
            for view in 0..2 {
                frequency[view].resize(interners[view].len(), 0);
                spread[view].resize(interners[view].len(), 0);
                for &(id, _) in &runs[view] {
                    frequency[view][id] += members.len();
                    spread[view][id] += 1;
                }
            }
            profiles.push(Profile {
                runs,
                totals: [0.0; 2],
                single_statement: function.single_statement,
                same_values: members
                    .iter()
                    .all(|&member| functions[member].values == function.values),
                tokens: function.shape.len(),
            });
        }
        let total = functions.len() as f64;
        let weights = frequency.each_ref().map(|counts| {
            counts
                .iter()
                .map(|&n| (1.0 + total / n as f64).log2())
                .collect::<Vec<_>>()
        });
        let mut postings: [Vec<Vec<usize>>; 2] =
            [0, 1].map(|view| vec![Vec::new(); weights[view].len()]);
        for (class, profile) in profiles.iter_mut().enumerate() {
            for view in 0..2 {
                profile.runs[view]
                    .iter_mut()
                    .for_each(|run| run.1 *= weights[view][run.0]);
                profile.totals[view] = profile.runs[view].iter().map(|run| run.1).sum();
                for &(id, _) in &profile.runs[view] {
                    if spread[view][id] <= COMMON_RUN {
                        postings[view][id].push(class);
                    }
                }
            }
        }
        Matcher {
            kind,
            nested: nested_classes(functions, &class_of),
            functions,
            files,
            classes,
            class_of,
            profiles,
            weights,
            postings,
            floor: MIN_EVIDENCE_RUNS * (1.0 + total).log2(),
        }
    }

    fn shared(&self, view: usize, a: usize, b: usize) -> f64 {
        let (a, b) = (&self.profiles[a].runs[view], &self.profiles[b].runs[view]);
        let (small, mut large) = if a.len() <= b.len() {
            (a, b.as_slice())
        } else {
            (b, a.as_slice())
        };
        let mut sum = 0.0;
        for run in small {
            let mut step = 1;
            while step < large.len() && large[step].0 < run.0 {
                step *= 2;
            }
            let reach = large.len().min(step + 1);
            large = &large[large[..reach].partition_point(|other| other.0 < run.0)..];
            match large.first() {
                Some(other) if other.0 == run.0 => sum += run.1.min(other.1),
                Some(_) => {}
                None => break,
            }
        }
        sum
    }

    fn relate(&self, a: usize, b: usize, in_check: bool) -> Option<Match> {
        if self.nested.contains(&(a, b)) || self.nested.contains(&(b, a)) {
            return None;
        }
        let (pa, pb) = (&self.profiles[a], &self.profiles[b]);
        let markup = self.kind.is_markup();
        let at_best = |v: usize| pa.totals[v].min(pb.totals[v]) / pa.totals[v].max(pb.totals[v]);
        if markup && at_best(0).max(at_best(1)) < RELATED {
            return None;
        }
        let names_only = pa.single_statement || pb.single_statement;
        let view = usize::from(names_only);
        let shared = [
            if names_only {
                0.0
            } else {
                self.shared(0, a, b)
            },
            self.shared(1, a, b),
        ];
        if shared[view] < self.floor {
            return None;
        }
        let jaccard = |v: usize| shared[v] / (pa.totals[v] + pb.totals[v] - shared[v]);
        let overlap = if names_only {
            jaccard(1)
        } else {
            jaccard(0).max(jaccard(1))
        };
        // Every element is compared, so a copy inside a bigger element is matched directly.
        let contained = if names_only || markup {
            0.0
        } else {
            shared[0] / pa.totals[0].min(pb.totals[0])
        };
        let found = |tier, relation, score| {
            Some(Match {
                tier,
                relation,
                score,
                evidence: shared[view],
            })
        };
        if overlap >= SIMILAR {
            return found(Tier::Similar, Relation::Similar, overlap);
        }
        if in_check && contained >= CONTAINED {
            return found(Tier::Similar, Relation::Contained, contained);
        }
        if names_only {
            return None;
        }
        if overlap >= RELATED {
            return found(Tier::Related, Relation::Similar, overlap);
        }
        (contained >= RELATED_CONTAINED).then(|| Match {
            tier: Tier::Related,
            relation: Relation::Contained,
            score: contained,
            evidence: shared[0],
        })
    }

    fn candidates(&self, class: usize, later_only: bool) -> Vec<usize> {
        let mut evidence: HashMap<usize, f64> = HashMap::new();
        for view in 0..2 {
            for &(id, _) in &self.profiles[class].runs[view] {
                for &other in &self.postings[view][id] {
                    if other != class && (!later_only || other > class) {
                        *evidence.entry(other).or_default() += self.weights[view][id];
                    }
                }
            }
        }
        let mut found: Vec<usize> = evidence
            .into_iter()
            .filter(|e| e.1 >= self.floor / 2.0)
            .map(|e| e.0)
            .collect();
        found.sort_unstable();
        found
    }

    fn self_match(&self, class: usize) -> bool {
        let profile = &self.profiles[class];
        if self.classes[class].len() < 2 {
            return false;
        }
        // Copies with the same names and values need no rarity evidence, only size: the rarity
        // floor grows with the project and would drop them.
        if profile.single_statement && profile.same_values && profile.tokens >= SAME_NAMES_TOKENS {
            return true;
        }
        profile.totals[usize::from(profile.single_statement)] >= self.floor
    }

    pub fn matches_of(&self, function: usize) -> Vec<(usize, Match)> {
        let class = self.class_of[function];
        let mut found = Vec::new();
        if self.self_match(class) {
            let itself = Match {
                tier: Tier::Exact,
                relation: Relation::Similar,
                score: 1.0,
                evidence: self.profiles[class].totals
                    [usize::from(self.profiles[class].single_statement)],
            };
            found.extend(
                self.classes[class]
                    .iter()
                    .filter(|&&m| m != function)
                    .map(|&m| (m, itself)),
            );
        }
        for other in self.candidates(class, false) {
            if let Some(matched) = self.relate(class, other, true) {
                found.extend(self.classes[other].iter().map(|&m| (m, matched)));
            }
        }
        found
    }

    pub fn best_matches(&self, function: usize, level: Tier) -> Vec<(usize, Match)> {
        let mut best: HashMap<usize, Match> = HashMap::new();
        for (other, found) in self
            .matches_of(function)
            .into_iter()
            .filter(|m| m.1.tier <= level)
        {
            best.entry(other)
                .and_modify(|kept| {
                    if found.score > kept.score {
                        *kept = found
                    }
                })
                .or_insert(found);
        }
        let mut ranked: Vec<_> = best.into_iter().collect();
        ranked.sort_by(|a, b| {
            a.1.tier
                .partial_cmp(&b.1.tier)
                .expect("tiers are ordered")
                .then(b.1.score.total_cmp(&a.1.score))
                .then(a.0.cmp(&b.0))
        });
        ranked
    }

    pub fn member(&self, function: usize) -> Member {
        let function = &self.functions[function];
        Member {
            path: self.files[function.file].clone(),
            start: function.lines.0,
            end: function.lines.1,
            name: function.name.clone(),
            bytes: function.bytes,
            unused: false,
        }
    }

    pub fn function_groups(&self, level: Tier) -> Vec<Group> {
        let (strict, loose) = self.edges(level);
        let (similar, home) = self.clusters(&strict);
        let mut groups = self.exact_groups(level, &similar, &home, &strict);
        if level >= Tier::Similar {
            groups.extend(
                similar
                    .iter()
                    .filter(|c| c.len() > 1)
                    .map(|c| self.group_of(c, &strict, Tier::Similar)),
            );
        }
        if level == Tier::Related {
            groups.extend(self.related_groups(&home, &loose));
        }
        groups
    }

    fn edges(&self, level: Tier) -> (Edges, Edges) {
        let mut strict: Vec<HashMap<usize, Edge>> = vec![HashMap::new(); self.classes.len()];
        let mut loose = strict.clone();
        let candidates = (level > Tier::Exact)
            .then_some(0..self.classes.len())
            .into_iter()
            .flatten();
        for class in candidates {
            for other in self.candidates(class, true) {
                let Some(found) = self.relate(class, other, false) else {
                    continue;
                };
                let edge = (found.score, found.evidence);
                for edges in if found.tier == Tier::Similar {
                    vec![&mut strict, &mut loose]
                } else {
                    vec![&mut loose]
                } {
                    edges[class].insert(other, edge);
                    edges[other].insert(class, edge);
                }
            }
        }
        (strict, loose)
    }

    fn exact_groups(
        &self,
        level: Tier,
        similar: &[Vec<usize>],
        home: &HashMap<usize, usize>,
        strict: &[HashMap<usize, Edge>],
    ) -> Vec<Group> {
        let merged = |class: &usize| similar[home[class]].len() > 1;
        (0..self.classes.len())
            .filter(|&c| self.self_match(c) && (level == Tier::Exact || !merged(&c)))
            .map(|c| self.group_of(&[c], strict, Tier::Exact))
            .collect()
    }

    fn related_groups(
        &self,
        home: &HashMap<usize, usize>,
        loose: &[HashMap<usize, Edge>],
    ) -> Vec<Group> {
        let (related, loose_home) = self.clusters(loose);
        let together = |a: &usize, b: &usize| {
            let same = |homes: &HashMap<usize, usize>| {
                homes.get(a).is_some_and(|h| homes.get(b) == Some(h))
            };
            same(home) || same(&loose_home)
        };
        let weaker = related.iter().filter(|cluster| {
            cluster.len() > 1
                && !cluster.iter().all(|c| {
                    home.get(c)
                        .is_some_and(|h| home.get(&cluster[0]) == Some(h))
                })
        });
        let mut groups: Vec<Group> = weaker
            .map(|cluster| self.group_of(cluster, loose, Tier::Related))
            .collect();
        let grouped: HashSet<usize> = home.keys().chain(loose_home.keys()).copied().collect();
        let mut stray = Vec::new();
        for (a, edges) in loose.iter().enumerate() {
            let alone = |b: &usize| !grouped.contains(&a) || !grouped.contains(b);
            stray.extend(
                edges
                    .keys()
                    .filter(|b| a < **b && alone(b) && !together(&a, b))
                    .map(|b| [a, *b]),
            );
        }
        stray.sort_unstable();
        groups.extend(
            stray
                .iter()
                .map(|pair| self.group_of(pair, loose, Tier::Related)),
        );
        groups
    }

    fn clusters(&self, edges: &[HashMap<usize, Edge>]) -> (Vec<Vec<usize>>, HashMap<usize, usize>) {
        let mut nodes: Vec<usize> = (0..self.classes.len())
            .filter(|&c| self.self_match(c) || !edges[c].is_empty())
            .collect();
        nodes.sort_by_key(|&c| std::cmp::Reverse(self.profiles[c].tokens));
        let mut clusters: Vec<Vec<usize>> = Vec::new();
        let mut cluster_of: HashMap<usize, usize> = HashMap::new();
        for node in nodes {
            let mut neighbours: Vec<usize> = edges[node]
                .keys()
                .filter_map(|n| cluster_of.get(n).copied())
                .collect();
            neighbours.sort_unstable();
            neighbours.dedup();
            let home = neighbours
                .into_iter()
                .find(|&c| clusters[c].iter().all(|m| edges[node].contains_key(m)));
            let home = home.unwrap_or_else(|| {
                clusters.push(Vec::new());
                clusters.len() - 1
            });
            clusters[home].push(node);
            cluster_of.insert(node, home);
        }
        clusters.retain(|cluster| cluster.len() > 1 || self.self_match(cluster[0]));
        let positions = clusters
            .iter()
            .enumerate()
            .flat_map(|(i, cluster)| cluster.iter().map(move |&c| (c, i)))
            .collect();
        (clusters, positions)
    }

    fn group_of(&self, cluster: &[usize], edges: &[HashMap<usize, Edge>], tier: Tier) -> Group {
        let mut members: Vec<Member> = cluster
            .iter()
            .flat_map(|&c| &self.classes[c])
            .map(|&f| self.member(f))
            .collect();
        members.sort_by(|a, b| (&a.path, a.start).cmp(&(&b.path, b.start)));
        let pairs: Vec<Edge> = cluster
            .iter()
            .flat_map(|a| cluster.iter().filter_map(|b| edges[*a].get(b).copied()))
            .collect();
        let similarity = pairs.iter().fold(1.0, |low: f64, edge| low.min(edge.0));
        let evidence = pairs.iter().fold(f64::MAX, |low, edge| low.min(edge.1));
        let remains = if similarity < 1.0 && !self.kind.is_markup() {
            members.len() * FUNCTION_REMAINS_LINES
        } else {
            0
        };
        group(self.kind, tier, similarity, evidence, remains, members)
    }
}

type Edge = (f64, f64);
type Edges = Vec<HashMap<usize, Edge>>;

/// The lines that go when copies of these lengths become one: all but the longest, scaled by how
/// much of them is alike, less the `added` lines of what replaces them. Kept free of files and
/// sources so it can be proved never to exceed the lines repeated.
pub fn saved_lines(lengths: &[usize], similarity: f64, added: usize) -> usize {
    let longest = lengths.iter().copied().max().unwrap_or(0);
    let repeated = lengths.iter().sum::<usize>() - longest;
    let alike = (repeated as f64 * similarity).round() as usize;
    alike.saturating_sub(added)
}

/// Lines saved when the unused copies are deleted and the rest are merged.
pub fn saved_with_deletions(deleted: usize, kept: usize, kept_merge: usize) -> usize {
    if kept < 2 {
        return deleted;
    }
    deleted + kept_merge
}

fn group(
    kind: Kind,
    tier: Tier,
    similarity: f64,
    evidence: f64,
    remains: usize,
    members: Vec<Member>,
) -> Group {
    let lengths: Vec<usize> = members.iter().map(|m| m.end - m.start + 1).collect();
    let lines = *lengths.iter().max().expect("a group has members");
    Group {
        id: String::new(),
        dismissed: false,
        kind,
        tier,
        evidence,
        similarity,
        lines,
        removable: saved_lines(&lengths, similarity, remains),
        differs: String::new(),
        members,
        parts: Vec::new(),
        trait_classes: None,
        apart: None,
    }
}

struct Run {
    key: u64,
    block: usize,
    first: usize,
    length: usize,
    tokens: usize,
    by_names: bool,
}

pub fn statement_groups(kind: Kind, blocks: &[Block], files: &[String]) -> Vec<Group> {
    let mut runs = Vec::new();
    for (block_index, block) in blocks.iter().enumerate() {
        for first in 0..block.statements.len() {
            let (mut shape, mut names, mut tokens) = (0, 0, 0);
            for (offset, statement) in block.statements[first..]
                .iter()
                .take(LONGEST_RUN)
                .enumerate()
            {
                shape = fold(shape, [statement.shape]);
                names = fold(names, [statement.names]);
                tokens += statement.tokens;
                if tokens < SAME_NAMES_TOKENS || (offset == 0 && statement.only_uses_component) {
                    continue;
                }
                let by_names = offset == 0 || tokens < SAME_SHAPE_TOKENS;
                let key = if by_names { names ^ 1 } else { shape };
                runs.push(Run {
                    key,
                    block: block_index,
                    first,
                    length: offset + 1,
                    tokens,
                    by_names,
                });
            }
        }
    }
    runs.sort_unstable_by_key(|run| run.key);
    runs.chunk_by(|a, b| a.key == b.key)
        .filter_map(|same| run_group(kind, same, blocks, files))
        .collect()
}

/// What a run of declarations says, literals and all. `None` when any statement is something else.
fn written(run: &Run, blocks: &[Block]) -> Option<u64> {
    let statements = &blocks[run.block].statements[run.first..run.first + run.length];
    statements.iter().try_fold(0, |seed, statement| {
        statement.declares.map(|declared| fold(seed, [declared]))
    })
}

/// Every literal and identifier a run writes.
fn values(run: &Run, blocks: &[Block]) -> u64 {
    let statements = &blocks[run.block].statements[run.first..run.first + run.length];
    fold(0, statements.iter().map(|statement| statement.values))
}

/// Route tables and re-export lists share a shape and nothing else. Two copies that say the same
/// thing are a repeat like any other.
fn only_shaped_alike(mut copies: impl Iterator<Item = Option<u64>>) -> bool {
    let mut seen = HashSet::new();
    copies.all(|copy| copy.is_some_and(|written| seen.insert(written)))
}

fn exits_early(run: &[Statement]) -> bool {
    run.iter().any(|s| s.returns == Returns::Sometimes)
        && run.iter().all(|s| s.returns != Returns::Always)
}

/// What a new function for a run of statements adds: itself, and a call in each copy.
pub fn new_function_lines(run: &[Statement], copies: usize) -> usize {
    let call = if exits_early(run) {
        CHECKED_CALL_LINES
    } else {
        CALL_LINES
    };
    NEW_FUNCTION_LINES + copies * call
}

/// Lines saved by one map entry per arm and a lookup in place of the branches, which keep their default.
pub fn lookup_saving(span: usize, default_lines: usize, arms: usize) -> usize {
    span.saturating_sub(default_lines + arms + LOOKUP_LINES)
}

/// A group per lookup that saves enough lines, with one member for each arm.
pub fn branch_groups(found: &[Branches], files: &[String]) -> Vec<Group> {
    found
        .iter()
        .filter_map(|branches| {
            let span = branches.span.1 - branches.span.0 + 1;
            let saved = lookup_saving(span, branches.default_lines, branches.arms.len());
            if saved < LEAST_LOOKUP_SAVING {
                return None;
            }
            let members = branches
                .arms
                .iter()
                .map(|(lines, bytes)| Member {
                    path: files[branches.file].clone(),
                    start: lines.0,
                    end: lines.1,
                    name: branches.function.clone(),
                    bytes: *bytes,
                    unused: false,
                })
                .collect();
            let mut group = group(Kind::Branches, Tier::Exact, 1.0, f64::MAX, 0, members);
            group.removable = saved;
            Some(group)
        })
        .collect()
}

fn run_group(kind: Kind, same: &[Run], blocks: &[Block], files: &[String]) -> Option<Group> {
    let tokens = same[0].tokens;
    let needed = if same[0].by_names && tokens < SAME_SHAPE_TOKENS {
        SAME_NAMES_COPIES
    } else {
        SAME_SHAPE_COPIES
    };
    if same.len() < needed {
        return None;
    }
    let mut found: Vec<(Member, Option<u64>, u64)> = same
        .iter()
        .map(|run| {
            let block = &blocks[run.block];
            let (first, last) = (
                &block.statements[run.first],
                &block.statements[run.first + run.length - 1],
            );
            let member = Member {
                path: files[block.file].clone(),
                start: first.lines.0,
                end: last.lines.1,
                name: block.function.clone(),
                bytes: (first.bytes.0, last.bytes.1),
                unused: false,
            };
            (member, written(run, blocks), values(run, blocks))
        })
        .collect();
    found.sort_by(|(a, ..), (b, ..)| (&a.path, a.bytes).cmp(&(&b.path, b.bytes)));
    found.dedup_by(|(next, ..), (kept, ..)| next.path == kept.path && next.bytes.0 < kept.bytes.1);
    let shaped_alike = only_shaped_alike(found.iter().map(|(_, written, _)| *written));
    let identical = found.iter().all(|(.., value)| *value == found[0].2);
    let members: Vec<Member> = found.into_iter().map(|(member, ..)| member).collect();
    if members.len() < needed {
        return None;
    }
    let first = &same[0];
    let run = &blocks[first.block].statements[first.first..first.first + first.length];
    let remains = match kind.is_markup() {
        true => 0,
        false => new_function_lines(run, members.len()),
    };
    let mut group = group(kind, Tier::Exact, 1.0, f64::MAX, remains, members);
    let small = group.small_repeat() && !identical;
    group.apart = (shaped_alike || small).then_some(Apart::Declarations);
    Some(group)
}

#[cfg(test)]
mod tests {
    use super::saved_with_deletions;

    #[test]
    fn deletions_add_to_the_merge_only_when_two_copies_are_left() {
        for (kept, saved) in [(0, 22), (1, 22), (2, 27)] {
            assert_eq!(saved_with_deletions(22, kept, 5), saved, "{kept} kept");
        }
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    #[kani::proof]
    #[kani::unwind(4)]
    fn saved_lines_never_exceed_the_repeated_lines() {
        let lengths: [usize; 3] = kani::any();
        kani::assume(
            lengths
                .iter()
                .all(|&length| (1..=100_000).contains(&length)),
        );
        let similarity: f64 = kani::any();
        kani::assume((0.0..=1.0).contains(&similarity));
        let [a, b, c] = lengths;
        assert!(saved_lines(&lengths, similarity, kani::any()) <= a + b + c - a.max(b).max(c));
    }

    #[kani::proof]
    fn lookup_saving_never_exceeds_the_span() {
        let (span, default_lines, arms): (usize, usize, usize) = kani::any();
        kani::assume(span <= 100_000 && default_lines <= 100_000 && arms <= 100_000);
        assert!(lookup_saving(span, default_lines, arms) <= span);
    }

    #[kani::proof]
    fn deletion_saving_is_bounded() {
        let (deleted, kept, kept_merge, kept_lines): (usize, usize, usize, usize) = kani::any();
        kani::assume(deleted <= 100_000 && kept_lines <= 100_000);
        kani::assume(kept_merge <= kept_lines);
        let saved = saved_with_deletions(deleted, kept, kept_merge);
        assert!(saved >= deleted);
        assert!(saved <= deleted + kept_lines);
        if kept < 2 {
            assert_eq!(saved, deleted);
        }
    }
}

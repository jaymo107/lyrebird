use crate::matching::{Match, Matcher, Tier};
use crate::unit::{self, Function, Signatures};
use crate::{Corpus, language, load, matchers, read};
use language::Language;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const LINE_WIDTH: usize = 100;
const STALE_SHOWN: usize = 10;
const WEAK_SHOWN: usize = 2;
const MIN_REMOVED_TOKENS: usize = 3;
const DIFF_FLAGS: [&str; 6] = [
    "--no-ext-diff",
    "--no-textconv",
    "--no-renames",
    "--diff-filter=M",
    "--relative",
    "--no-color",
];

type Line = Vec<u64>;

struct Hunk {
    old_start: usize,
    old_len: usize,
    new_start: usize,
    new_len: usize,
    removed: Vec<(usize, Line)>,
    added: Vec<Line>,
}

impl Hunk {
    fn parse(header: &str) -> Option<Hunk> {
        let mut parts = header.split_whitespace().skip(1);
        let (old_start, old_len) = range(parts.next()?.strip_prefix('-')?)?;
        let (new_start, new_len) = range(parts.next()?.strip_prefix('+')?)?;
        Some(Hunk {
            old_start,
            old_len,
            new_start,
            new_len,
            removed: Vec::new(),
            added: Vec::new(),
        })
    }

    fn fill(&mut self, old: &Signatures, new: &Signatures) {
        self.removed = old
            .range(self.old_start..self.old_start + self.old_len)
            .map(|(line, tokens)| (*line, tokens.clone()))
            .collect();
        self.added = new
            .range(self.new_start..self.new_start + self.new_len)
            .map(|(_, tokens)| tokens.clone())
            .collect();
    }

    fn live(&self) -> bool {
        let removed = self.removed.iter().flat_map(|(_, tokens)| tokens);
        removed.ne(self.added.iter().flatten())
    }

    fn before_limit(&self) -> usize {
        if self.old_len == 0 {
            return self.old_start;
        }
        self.old_start - 1
    }

    fn after_limit(&self) -> usize {
        if self.old_len == 0 {
            return self.old_start + 1;
        }
        self.old_start + self.old_len
    }

    fn touches(&self, (start, end): (usize, usize)) -> bool {
        if self.old_len == 0 {
            return start <= self.old_start && self.old_start < end;
        }
        self.old_start <= end && start < self.after_limit()
    }
}

fn range(text: &str) -> Option<(usize, usize)> {
    match text.split_once(',') {
        Some((start, len)) => Some((start.parse().ok()?, len.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

fn shifted(hunks: &[Hunk], line: usize) -> usize {
    let mut delta = 0isize;
    for hunk in hunks {
        if hunk.after_limit() <= line {
            delta += hunk.new_len as isize - hunk.old_len as isize;
            continue;
        }
        if hunk.old_len > 0 && hunk.old_start <= line {
            let inside = (line - hunk.old_start).min(hunk.new_len.saturating_sub(1));
            return (hunk.new_start + inside).max(1);
        }
        break;
    }
    line.checked_add_signed(delta).unwrap_or(1)
}

pub fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let reason = stderr.lines().next().unwrap_or("no output");
    Err(format!("git {} failed: {reason}", args[0]))
}

fn merge_base(root: &Path, base: &str) -> Result<String, String> {
    if base.starts_with('-') {
        return Err(format!("base {base} looks like an option"));
    }
    let found = git(root, &["merge-base", base, "HEAD"])?;
    Ok(String::from_utf8_lossy(&found).trim().to_string())
}

fn diff(root: &Path, sha: &str) -> Result<Vec<(String, Vec<Hunk>)>, String> {
    let run = |extra: &[&str]| {
        let mut args = vec!["diff"];
        args.extend(extra);
        args.extend(DIFF_FLAGS);
        args.extend([sha, "--"]);
        git(root, &args)
    };
    let names = run(&["--name-only", "-z"])?;
    let patch = String::from_utf8_lossy(&run(&["-U0"])?).into_owned();
    let mut files: Vec<Vec<Hunk>> = Vec::new();
    for line in patch.lines() {
        if line.starts_with("diff --git ") {
            files.push(Vec::new());
        } else if let (Some(file), Some(hunk)) = (files.last_mut(), Hunk::parse(line))
            && line.starts_with("@@ ")
        {
            file.push(hunk);
        }
    }
    let names: Vec<String> = names
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect();
    if names.len() != files.len() {
        return Err("git diff gave output that lyrebird cannot split by file".to_string());
    }
    Ok(names.into_iter().zip(files).collect())
}

struct Changes {
    old: HashMap<PathBuf, Vec<u8>>,
    hunks: HashMap<PathBuf, Vec<Hunk>>,
}

fn changes(root: &Path, base: &str, languages: &[Language]) -> Result<Changes, String> {
    let sha = merge_base(root, base)?;
    let mut changes = Changes {
        old: HashMap::new(),
        hunks: HashMap::new(),
    };
    for (name, mut hunks) in diff(root, &sha)? {
        let path = root.join(&name);
        let mut known = language::for_path(languages, &path).peekable();
        if known.peek().is_none() || !path.is_file() {
            continue;
        }
        let old = git(root, &["show", &format!("{sha}:./{name}")])?;
        let (before, after) = (
            unit::signatures(known.clone(), &old),
            unit::signatures(known, &read(&path)),
        );
        hunks.iter_mut().for_each(|hunk| hunk.fill(&before, &after));
        changes.old.insert(path.clone(), old);
        changes.hunks.insert(path, hunks);
    }
    Ok(changes)
}

struct Source {
    signatures: Signatures,
    lines: Vec<String>,
}

struct Sources<'a> {
    root: &'a Path,
    corpus: &'a Corpus,
    old: &'a HashMap<PathBuf, Vec<u8>>,
    languages: &'a [Language],
    cache: HashMap<usize, Source>,
}

impl Sources<'_> {
    fn get(&mut self, file: usize) -> &Source {
        self.cache.entry(file).or_insert_with(|| {
            let path = self.root.join(&self.corpus.files[file]);
            let bytes = self.old.get(&path).cloned().unwrap_or_else(|| read(&path));
            Source {
                signatures: unit::signatures(language::for_path(self.languages, &path), &bytes),
                lines: String::from_utf8_lossy(&bytes)
                    .lines()
                    .map(str::to_string)
                    .collect(),
            }
        })
    }
}

enum Probe {
    Removed {
        lines: Vec<Line>,
        added: Vec<Line>,
    },
    Inserted {
        before: Line,
        after: Line,
        added: Vec<Line>,
    },
}

type Sibling<'a> = [(usize, &'a Line)];

impl Probe {
    fn new(hunk: &Hunk, signatures: &Signatures, (start, end): (usize, usize)) -> Option<Probe> {
        let removed: Vec<&(usize, Line)> = hunk
            .removed
            .iter()
            .filter(|(line, tokens)| (start..=end).contains(line) && !hunk.added.contains(tokens))
            .collect();
        if removed
            .iter()
            .map(|(_, tokens)| tokens.len())
            .sum::<usize>()
            >= MIN_REMOVED_TOKENS
        {
            return Some(Probe::Removed {
                lines: removed.iter().map(|(_, tokens)| tokens.clone()).collect(),
                added: hunk.added.clone(),
            });
        }
        if !hunk.removed.is_empty() || hunk.before_limit() < start || hunk.after_limit() > end {
            return None;
        }
        let before = signatures.range(start..=hunk.before_limit()).next_back()?;
        let after = signatures.range(hunk.after_limit()..=end).next()?;
        Some(Probe::Inserted {
            before: before.1.clone(),
            after: after.1.clone(),
            added: hunk.added.clone(),
        })
    }

    fn hit(&self, sibling: &Sibling) -> Option<(usize, bool)> {
        let has = |line: &Line| sibling.iter().any(|(_, tokens)| *tokens == line);
        match self {
            Probe::Removed { lines, added } => {
                if !lines.iter().all(has) || (!added.is_empty() && added.iter().all(has)) {
                    return None;
                }
                let first = sibling.iter().find(|(_, tokens)| **tokens == lines[0])?;
                Some((first.0, false))
            }
            Probe::Inserted {
                before,
                after,
                added,
            } => {
                if added.iter().all(has) {
                    return None;
                }
                let pair = sibling
                    .windows(2)
                    .find(|pair| pair[0].1 == before && pair[1].1 == after)?;
                Some((pair[0].0, true))
            }
        }
    }
}

struct Stale {
    line: usize,
    insertion: bool,
}

struct Shown {
    other: usize,
    found: Match,
    stale: Option<Stale>,
}

struct Context<'a> {
    corpus: &'a Corpus,
    functions: &'a [Function],
    matcher: Matcher<'a>,
    hunks: &'a HashMap<usize, Vec<Hunk>>,
    touched: Vec<bool>,
    sources: Sources<'a>,
    level: Tier,
}

impl Context<'_> {
    fn shown(&mut self, index: usize) -> Vec<Shown> {
        let function = &self.functions[index];
        let signatures = &self.sources.get(function.file).signatures;
        let probes: Vec<Probe> = self.hunks[&function.file]
            .iter()
            .filter(|hunk| hunk.live() && hunk.touches(function.lines))
            .filter_map(|hunk| Probe::new(hunk, signatures, function.lines))
            .collect();
        let mut shown = Vec::new();
        for (other, found) in self.matcher.best_matches(index, self.level) {
            let sibling = &self.functions[other];
            let nested = sibling.file == function.file
                && sibling.lines.0 <= function.lines.1
                && function.lines.0 <= sibling.lines.1;
            if self.touched[other] || nested {
                continue;
            }
            let signatures = &self.sources.get(sibling.file).signatures;
            let lines: Vec<(usize, &Line)> = signatures
                .range(sibling.lines.0..=sibling.lines.1)
                .map(|(line, tokens)| (*line, tokens))
                .collect();
            let stale = probes
                .iter()
                .find_map(|probe| probe.hit(&lines))
                .map(|(line, insertion)| Stale { line, insertion });
            shown.push(Shown {
                other,
                found,
                stale,
            });
        }
        if shown.iter().any(|item| item.stale.is_some()) {
            shown.retain(|item| item.stale.is_some());
        } else if shown.len() > WEAK_SHOWN {
            shown.clear();
        }
        shown
    }

    fn render(&mut self, out: &mut String, index: usize, shown: &[Shown]) {
        let function = &self.functions[index];
        let hunks = self.hunks;
        let current =
            |file: usize, line: usize| hunks.get(&file).map_or(line, |hunks| shifted(hunks, line));
        writeln!(
            out,
            "{}:{}-{} {}",
            self.corpus.files[function.file],
            current(function.file, function.lines.0),
            current(function.file, function.lines.1),
            function.name
        )
        .expect("writing to a String");
        for item in shown.iter().take(STALE_SHOWN) {
            let other = &self.functions[item.other];
            writeln!(
                out,
                "  unchanged {} {:.2} {}:{}-{} {}",
                item.found.label(),
                item.found.score,
                self.corpus.files[other.file],
                current(other.file, other.lines.0),
                current(other.file, other.lines.1),
                other.name
            )
            .expect("writing to a String");
            if let Some(stale) = &item.stale {
                let words = if stale.insertion {
                    "same code at"
                } else {
                    "still has"
                };
                let text: String = self.sources.get(other.file).lines[stale.line - 1]
                    .trim()
                    .chars()
                    .take(LINE_WIDTH)
                    .collect();
                writeln!(
                    out,
                    "    {words} {}: {text}",
                    current(other.file, stale.line)
                )
                .expect("writing to a String");
            }
        }
        if shown.len() > STALE_SHOWN {
            writeln!(out, "  +{} more", shown.len() - STALE_SHOWN).expect("writing to a String");
        }
    }
}

pub fn run(root: &Path, base: &str, level: Tier) -> Result<(String, bool), String> {
    let languages = language::all();
    let mut changes = changes(root, base, &languages)?;
    let corpus = load(&languages, root, &[], &changes.old);
    let hunks: HashMap<usize, Vec<Hunk>> = corpus
        .files
        .iter()
        .enumerate()
        .filter_map(|(file, name)| Some((file, changes.hunks.remove(&root.join(name))?)))
        .collect();
    let (mut out, mut stale) = (String::new(), false);
    let halves = [&corpus.code, &corpus.markup];
    for (half, matcher) in halves.into_iter().zip(matchers(&corpus)) {
        let touched: Vec<bool> = half
            .functions
            .iter()
            .map(|function| {
                hunks.get(&function.file).is_some_and(|hunks| {
                    hunks
                        .iter()
                        .any(|hunk| hunk.live() && hunk.touches(function.lines))
                })
            })
            .collect();
        let markup = matcher.kind.is_markup();
        let mut context = Context {
            corpus: &corpus,
            functions: &half.functions,
            matcher,
            hunks: &hunks,
            touched,
            sources: Sources {
                root,
                corpus: &corpus,
                old: &changes.old,
                languages: &languages,
                cache: HashMap::new(),
            },
            level,
        };
        let mut found: Vec<(usize, Vec<Shown>)> = Vec::new();
        for index in 0..half.functions.len() {
            if context.touched[index] {
                found.push((index, context.shown(index)));
            }
        }
        found.retain(|(_, shown)| !shown.is_empty());
        if markup {
            found = innermost(&half.functions, found);
        }
        for (index, shown) in found {
            stale |= shown.iter().any(|item| item.stale.is_some());
            context.render(&mut out, index, &shown);
        }
    }
    if out.is_empty() {
        out.push_str("no unchanged copies to look at\n");
    }
    Ok((out, stale))
}

/// An edit touches every element around it. Keep the closest one that names each old line, or the
/// closest with a copy when nothing around the edit has an old line.
fn innermost(elements: &[Function], found: Vec<(usize, Vec<Shown>)>) -> Vec<(usize, Vec<Shown>)> {
    let is_stale = |shown: &[Shown]| shown.iter().any(|item| item.stale.is_some());
    let (strong, weak): (Vec<_>, Vec<_>) = found
        .into_iter()
        .rev()
        .partition(|(_, shown)| is_stale(shown));
    let mut kept: Vec<(usize, Vec<Shown>)> = Vec::new();
    let mut named = HashSet::new();
    for (index, mut shown) in strong {
        shown.retain(|item| {
            let line = item.stale.as_ref().map(|stale| stale.line);
            named.insert((elements[item.other].file, line))
        });
        if !shown.is_empty() {
            kept.push((index, shown));
        }
    }
    for (index, shown) in weak {
        let (file, (start, end)) = (elements[index].file, elements[index].bytes);
        let overlaps =
            |other: &Function| other.file == file && other.bytes.0 < end && start < other.bytes.1;
        if !kept.iter().any(|(other, _)| overlaps(&elements[*other])) {
            kept.push((index, shown));
        }
    }
    kept.sort_by_key(|(index, _)| *index);
    kept
}

#[cfg(kani)]
mod proofs {
    use super::*;

    // Assumed rather than checked by `Hunk::parse`: `git diff -U0` never writes anything else.
    // The new side is the old one moved by the hunks above, and hunks do not overlap.
    fn git_hunks<const COUNT: usize>() -> [Hunk; COUNT] {
        let (mut free, mut delta) = (1, 0isize);
        std::array::from_fn(|_| {
            // Narrow types keep the solver fast; most of each `usize` stays zero.
            let (old_start, old_len, new_len): (u16, u8, u8) = kani::any();
            let (old_start, old_len, new_len) = (
                usize::from(old_start),
                usize::from(old_len),
                usize::from(new_len),
            );
            kani::assume(old_len > 0 || new_len > 0);
            // An empty side names the line before it.
            let first = old_start + usize::from(old_len == 0);
            kani::assume(first >= free);
            free = first + old_len;
            let new_start = first
                .checked_add_signed(delta)
                .expect("earlier hunks remove only lines above this one")
                - usize::from(new_len == 0);
            delta += new_len as isize - old_len as isize;
            Hunk {
                old_start,
                old_len,
                new_start,
                new_len,
                removed: Vec::new(),
                added: Vec::new(),
            }
        })
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn shifted_lines_stay_in_order_and_unchanged_ones_move_with_the_hunks_above() {
        // Two, not three: three take minutes, and two already cover a line between hunks.
        let hunks: [Hunk; 2] = git_hunks();
        let (line, later): (u16, u16) = kani::any();
        let (line, later) = (usize::from(line), usize::from(later));
        kani::assume(1 <= line && line <= later);
        let moved = shifted(&hunks, line);
        assert!(1 <= moved && moved <= shifted(&hunks, later));
        let (mut removed, mut delta) = (false, 0isize);
        for hunk in &hunks {
            removed |= (hunk.old_start..hunk.old_start + hunk.old_len).contains(&line);
            if hunk.old_start + hunk.old_len.max(1) <= line {
                delta += hunk.new_len as isize - hunk.old_len as isize;
            }
        }
        if !removed {
            assert!(line.checked_add_signed(delta) == Some(moved));
        }
    }

    #[kani::proof]
    fn a_hunk_touches_the_lines_it_removes_or_splits() {
        let [hunk]: [Hunk; 1] = git_hunks();
        let (start, end): (u16, u16) = kani::any();
        let (start, end) = (usize::from(start), usize::from(end));
        kani::assume(1 <= start && start <= end);
        let at = hunk.old_start;
        let expected = match hunk.old_len {
            0 => start <= at && at < end,
            len => start.max(at) <= end.min(at + len - 1),
        };
        assert!(hunk.touches((start, end)) == expected);
    }
}

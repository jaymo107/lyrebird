mod changed;
mod component;
mod language;
mod matching;
mod report;
mod shared;
mod traits;
mod unit;
mod unused;

use clap::Parser;
use component::Files;
use ignore::WalkBuilder;
use language::Language;
use matching::{Apart, Group, Kind, Match, Matcher, Member, Tier, set_apart, statement_groups};
use report::Report;
use std::collections::HashMap;
use std::io::{ErrorKind, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use unit::Parsed;

macro_rules! output {
    ($($arg:tt)*) => {
        write_output(format_args!($($arg)*))?
    };
}

fn write_output(text: std::fmt::Arguments) -> Result<(), String> {
    let mut stdout = std::io::stdout().lock();
    match stdout.write_fmt(text).and_then(|()| stdout.flush()) {
        Err(error) if error.kind() != ErrorKind::BrokenPipe => {
            Err(format!("cannot write output: {error}"))
        }
        _ => Ok(()),
    }
}

const SKIPPED_DIRECTORIES: [&str; 2] = ["tests", "test"];
const STACK_BYTES: usize = 256 << 20;
const MATCHES_SHOWN: usize = 3;
const PASSAGE_MEMBERS_SHOWN: usize = 3;

#[derive(Parser)]
#[command(version, about = "Find duplicated code")]
enum Command {
    /// What is duplicated here?
    Scan {
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Only report groups with a member under this path
        #[arg(long)]
        only: Option<String>,
        /// Maximum characters of text output
        #[arg(long, default_value_t = 8000)]
        budget: usize,
        /// No budget, no member cap
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
        /// Start the listing at this group
        #[arg(long, default_value = "1", conflicts_with = "json")]
        from: NonZeroUsize,
        /// How loose a match may be
        #[arg(long, value_enum, default_value = "similar")]
        level: Tier,
        /// Do not mark copies that nothing refers to (saves reading the whole repository again)
        #[arg(long)]
        no_unused: bool,
    },
    /// Leave this group out of `scan` from now on
    Dismiss {
        /// Group ids, as `scan` prints them
        #[arg(required = true)]
        ids: Vec<String>,
        /// The folder you scan
        #[arg(long, default_value = ".")]
        root: PathBuf,
    },
    /// Is there already something like this?
    Check {
        files: Vec<PathBuf>,
        /// Which similar code did you not change? Compares with BASE (default HEAD)
        #[arg(
            long,
            value_name = "BASE",
            require_equals = true,
            num_args = 0..=1,
            default_missing_value = "HEAD"
        )]
        changed: Option<String>,
        #[arg(long, default_value = ".")]
        root: PathBuf,
        /// Exit 1 when anything matches
        #[arg(long)]
        fail: bool,
        #[arg(long, value_enum, default_value = "similar")]
        level: Tier,
    },
    /// What is nothing in this repository referring to?
    Unused {
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Maximum characters of text output
        #[arg(long, default_value_t = 8000)]
        budget: usize,
        /// No budget
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Did it go down?
    Compare { before: PathBuf, after: PathBuf },
}

struct Corpus {
    files: Vec<String>,
    code: Parsed,
    markup: Parsed,
    apart: HashMap<String, Apart>,
}

fn discover(root: &Path, languages: &[Language]) -> Vec<PathBuf> {
    let dependencies: Vec<&'static str> = languages
        .iter()
        .map(|language| language.dependencies)
        .collect();
    let installed = language::composer_folder(root);
    let walk = WalkBuilder::new(root)
        .require_git(false)
        .filter_entry(move |entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let skipped = SKIPPED_DIRECTORIES.contains(&name.as_str())
                || dependencies.contains(&name.as_str())
                || entry.path().components().eq(installed.components())
                || entry.file_type().is_some_and(|kind| kind.is_dir())
                    && language::is_vendor_dir(entry.path());
            entry.depth() == 0 || !skipped
        })
        .build();
    let mut paths: Vec<PathBuf> = walk
        .filter_map(|entry| entry.map_err(|error| eprintln!("warning: {error}")).ok())
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .map(ignore::DirEntry::into_path)
        .filter(|path| {
            language::for_path(languages, path)
                .next()
                .is_some_and(|language| !language.skips(path))
        })
        .collect();
    paths.sort();
    paths
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|error| {
        eprintln!("warning: cannot read {}: {error}", path.display());
        Vec::new()
    })
}

/// Runs `work` over the items on several threads and returns the results in the items' order. Each
/// thread takes the next item when it is free, because large files tend to sit next to each other.
fn in_parallel<T: Sync, R: Send>(items: &[T], work: impl Fn(usize, &T) -> R + Sync) -> Vec<R> {
    on_threads(usize::MAX, items, work)
}

/// `in_parallel` on at most `limit` threads.
fn on_threads<T: Sync, R: Send>(
    limit: usize,
    items: &[T],
    work: impl Fn(usize, &T) -> R + Sync,
) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(limit)
        .min(items.len());
    let next = &AtomicUsize::new(0);
    let work = &work;
    let mut done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(STACK_BYTES)
                    .spawn_scoped(scope, move || {
                        std::iter::from_fn(|| {
                            let at = next.fetch_add(1, Ordering::Relaxed);
                            Some((at, work(at, items.get(at)?)))
                        })
                        .collect::<Vec<_>>()
                    })
                    .expect("thread starts")
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("work does not panic"))
            .collect()
    });
    done.sort_unstable_by_key(|(at, _)| *at);
    done.into_iter().map(|(_, result)| result).collect()
}

fn load(
    languages: &[Language],
    root: &Path,
    extra: &[PathBuf],
    replacements: &HashMap<PathBuf, Vec<u8>>,
) -> Corpus {
    let mut paths = discover(root, languages);
    for path in extra {
        if !paths.contains(path) {
            paths.push(path.clone());
        }
    }
    let files: Vec<String> = paths
        .iter()
        .map(|path| {
            path.strip_prefix(root)
                .unwrap_or(path)
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let generated = language::apart::generator_folder(root);
    let parsed = in_parallel(&paths, |number, path| {
        let source = replacements
            .get(path)
            .map_or_else(|| read(path), Clone::clone);
        let mut halves = <[Parsed; 2]>::default();
        for language in language::for_path(languages, path) {
            halves[usize::from(language.markup)].extend(unit::parse(language, &source, number));
        }
        let apart = language::apart::reason(root, path, &source, generated.as_deref());
        (halves, apart)
    });
    let apart = files
        .iter()
        .zip(&parsed)
        .filter_map(|(file, (_, apart))| Some((file.clone(), (*apart)?)))
        .collect();
    let mut corpus = Corpus {
        files,
        apart,
        code: Parsed::default(),
        markup: Parsed::default(),
    };
    for ([code, markup], _) in parsed {
        corpus.code.extend(code);
        corpus.markup.extend(markup);
    }
    corpus
}

fn matchers(corpus: &Corpus) -> [Matcher<'_>; 2] {
    [
        (Kind::Functions, &corpus.code),
        (Kind::Elements, &corpus.markup),
    ]
    .map(|(kind, half)| Matcher::new(kind, &half.functions, &corpus.files))
}

fn passages(corpus: &Corpus) -> Vec<Group> {
    [
        (Kind::Statements, &corpus.code),
        (Kind::Siblings, &corpus.markup),
    ]
    .into_iter()
    .flat_map(|(kind, half)| statement_groups(kind, &half.blocks, &corpus.files))
    .collect()
}

fn ranked_groups(mut groups: Vec<Group>, sources: &mut Files) -> Vec<Group> {
    groups
        .iter_mut()
        .filter(|group| group.kind.is_markup())
        .for_each(|group| sources.price(group));
    report::rank(&mut groups);
    groups
}

fn lookups(corpus: &Corpus) -> Vec<Group> {
    let mut groups = matching::branch_groups(&corpus.code.branches, &corpus.files);
    set_apart(&mut groups, &corpus.apart);
    report::rank(&mut groups);
    groups
}

fn all_groups(corpus: &Corpus, matchers: &[Matcher], level: Tier) -> Vec<Group> {
    let found: Vec<Vec<Group>> = std::thread::scope(|scope| {
        let halves: Vec<_> = matchers
            .iter()
            .map(|matcher| scope.spawn(move || matcher.function_groups(level)))
            .collect();
        halves
            .into_iter()
            .map(|half| half.join().expect("matching does not panic"))
            .collect()
    });
    let (related, mut groups): (Vec<Group>, Vec<Group>) = found
        .into_iter()
        .flatten()
        .partition(|g| g.tier == Tier::Related);
    groups.extend(passages(corpus));
    groups.extend(related);
    traits::reprice(&mut groups, &corpus.code.classes, &corpus.files);
    set_apart(&mut groups, &corpus.apart);
    groups
}

fn under(path: &str, only: &str) -> bool {
    path == only
        || path
            .strip_prefix(only)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|error| format!("cannot read {}: {error}", path.display()))
}

fn scan(
    root: &Path,
    only: Option<String>,
    budget: Option<usize>,
    json: bool,
    from: usize,
    level: Tier,
    mark_unused: bool,
) -> Result<(), String> {
    let languages = language::all();
    let root = canonical(root)?;
    let corpus = load(&languages, &root, &[], &HashMap::new());
    let only = only.map(|only| {
        only.trim_start_matches("./")
            .trim_end_matches('/')
            .to_string()
    });
    if let Some(only) = &only
        && !corpus.files.iter().any(|file| under(file, only))
    {
        return Err(format!("--only {only} matches no scanned file"));
    }
    let has_declarations = |path: &str| {
        language::for_path(&languages, Path::new(path))
            .any(|language| language.declarations.is_some())
    };
    let dismissed = report::dismissed(&root);
    let mut sources = Files::new(&root, &languages);
    // The unused pass reads the whole repository again, so it runs while the matching does.
    let (groups, more) = std::thread::scope(|scope| {
        let unused = (mark_unused && corpus.files.iter().any(|file| has_declarations(file)))
            .then(|| scope.spawn(|| unused::to_mark(&languages, &root)));
        let matchers = matchers(&corpus);
        let bodies = shared::bodies(&corpus.code, &corpus.files);
        let lookups = lookups(&corpus);
        let mut build = |level| {
            let mut groups = ranked_groups(all_groups(&corpus, &matchers, level), &mut sources);
            // Last, so a lookup never hides a group and one already listed is dropped.
            groups.extend(lookups.clone());
            report::drop_repeated(&mut groups, |group| {
                shared::price(group, &bodies, &mut sources)
            });
            let mut groups = component::combine(groups);
            report::rank_listed(&mut groups);
            if let Some(only) = &only {
                groups.retain(|group| group.members.iter().any(|member| under(&member.path, only)));
            }
            // Naming a group reads its files, so only listed groups are named when none are hidden.
            if !dismissed.is_empty() {
                sources.load_all(&groups);
                for group in &mut groups {
                    report::identify(group, &mut sources);
                    group.dismissed = dismissed.contains(&group.id);
                }
            }
            groups
        };
        let mut groups = build(level);
        let more = level.next().map(|next| {
            (
                next,
                build(next)
                    .iter()
                    .filter(|group| {
                        group.tier == next
                            && !group.dismissed
                            && (budget.is_none() || group.worth_listing())
                    })
                    .count(),
            )
        });
        if let Some(unused) = unused {
            let items = unused.join().expect("the unused pass does not panic");
            report::mark_unused(&mut groups, &items);
            report::rank_listed(&mut groups);
        }
        (groups, more)
    });
    let mut report = Report {
        version: report::VERSION.to_string(),
        root: root.to_string_lossy().into_owned(),
        level,
        files: corpus.files.len(),
        functions: corpus.code.functions.len(),
        groups,
    };
    if json {
        report.groups.retain(|group| !group.dismissed);
        sources.load_all(&report.groups);
        report
            .groups
            .iter_mut()
            .for_each(|group| report::describe(group, &mut sources));
        output!(
            "{}\n",
            serde_json::to_string(&report).expect("report serializes")
        );
    } else {
        output!(
            "{}",
            report::text(&mut report, &mut sources, budget, more, from)?
        );
    }
    Ok(())
}

fn unused_command(path: &Path, budget: Option<usize>, json: bool) -> Result<(), String> {
    let root = canonical(path)?;
    let found = unused::find(&language::all(), &root)?;
    let root = root.to_string_lossy();
    match json {
        true => output!("{}\n", report::unused_json(&root, &found)),
        false => output!("{}", report::unused_text(&root, &found, budget)),
    }
    Ok(())
}

fn check(files: &[PathBuf], root: &Path, level: Tier) -> Result<bool, String> {
    let languages = language::all();
    let root = canonical(root)?;
    let queries = files
        .iter()
        .map(|file| {
            let path = canonical(file)?;
            language::for_path(&languages, &path)
                .next()
                .ok_or_else(|| format!("{}: no language for this file type", file.display()))?;
            Ok(path)
        })
        .collect::<Result<Vec<PathBuf>, String>>()?;
    let corpus = load(&languages, &root, &queries, &HashMap::new());
    let query_names: Vec<String> = queries
        .iter()
        .map(|q| {
            q.strip_prefix(&root)
                .unwrap_or(q)
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let matchers = matchers(&corpus);
    let mut sources = Files::new(&root, &languages);
    let mut found = false;
    let mut printed: Vec<Member> = Vec::new();
    for (half, matcher) in [&corpus.code, &corpus.markup].into_iter().zip(&matchers) {
        let mut listed: Vec<Vec<Member>> = Vec::new();
        for (index, function) in half.functions.iter().enumerate() {
            if !query_names.contains(&corpus.files[function.file]) {
                continue;
            }
            let member = matcher.member(index);
            let mut ranked: Vec<(Member, Match)> = matcher
                .best_matches(index, level)
                .into_iter()
                .map(|(other, found)| (matcher.member(other), found))
                .collect();
            if matcher.kind.is_markup() {
                ranked.retain(|(other, _)| {
                    let home = |copies: &Vec<Member>, wanted: &Member| {
                        copies.iter().position(|copy| copy.contains(wanted))
                    };
                    !listed.iter().any(|copies| {
                        let (mine, theirs) = (home(copies, &member), home(copies, other));
                        mine.is_some() && theirs.is_some() && mine != theirs
                    })
                });
                if !sources.worth_merging(&member, &ranked) {
                    continue;
                }
                let others = ranked.iter().map(|m| m.0.clone());
                listed.push(std::iter::once(member.clone()).chain(others).collect());
            }
            if ranked.is_empty() {
                continue;
            }
            found = true;
            output!(
                "{}:{}-{} {}\n",
                member.path,
                member.start,
                member.end,
                member.name
            );
            printed.push(member);
            for (other, found) in ranked.into_iter().take(MATCHES_SHOWN) {
                output!(
                    "  {} {:.2} {}:{}-{} {}\n",
                    found.label(),
                    found.score,
                    other.path,
                    other.start,
                    other.end,
                    other.name
                );
            }
        }
    }
    let ours = |member: &Member| query_names.contains(&member.path);
    let mut groups = ranked_groups(passages(&corpus), &mut sources);
    set_apart(&mut groups, &corpus.apart);
    groups.retain(|group| !group.kind.is_markup() || group.worth_listing());
    found |= groups.iter().any(|group| group.members.iter().any(ours));
    report::drop_repeated(&mut groups, |_| {});
    for group in &groups {
        let (mut mine, others): (Vec<&Member>, Vec<&Member>) =
            group.members.iter().partition(|member| ours(member));
        let covered = |member: &Member| printed.iter().any(|function| function.contains(member));
        if mine.iter().all(|member| covered(member)) {
            continue;
        }
        mine.sort_by_key(|member| covered(member));
        // Copies elsewhere are what the reader cannot already see, so they get all slots but one.
        let first = PASSAGE_MEMBERS_SHOWN
            .saturating_sub(others.len())
            .clamp(1, mine.len());
        let ordered = [&mine[..first], &others, &mine[first..]].concat();
        let mut out = format!(
            "{} x{}, {} lines each\n",
            group.kind.name(),
            group.members.len(),
            group.lines
        );
        report::member_lines(&mut out, &ordered, PASSAGE_MEMBERS_SHOWN);
        output!("{out}");
    }
    if !found {
        output!("no matches\n");
    }
    Ok(found)
}

fn check_command(
    files: &[PathBuf],
    changed: Option<&str>,
    root: &Path,
    level: Tier,
) -> Result<bool, String> {
    match (changed, files.is_empty()) {
        (Some(_), false) => Err("--changed cannot be combined with files".to_string()),
        (None, true) => Err("give files to check, or --changed".to_string()),
        (None, false) => check(files, root, level),
        (Some(base), true) => {
            let (out, stale) = changed::run(&canonical(root)?, base, level)?;
            output!("{out}");
            Ok(stale)
        }
    }
}

fn read_report(path: &Path) -> Result<Report, String> {
    let bytes =
        std::fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|error| {
        format!(
            "{} is not a lyrebird --json report: {error}",
            path.display()
        )
    })
}

fn run(command: Command) -> Result<ExitCode, String> {
    match command {
        Command::Scan {
            path,
            only,
            budget,
            all,
            json,
            from,
            level,
            no_unused,
        } => scan(
            &path,
            only,
            (!all).then_some(budget),
            json,
            from.get(),
            level,
            !no_unused,
        )?,
        Command::Dismiss { ids, root } => report::dismiss(&root, &ids)?,
        Command::Check {
            files,
            changed,
            root,
            fail,
            level,
        } => {
            if check_command(&files, changed.as_deref(), &root, level)? && fail {
                return Ok(ExitCode::from(1));
            }
        }
        Command::Unused {
            path,
            budget,
            all,
            json,
        } => unused_command(&path, (!all).then_some(budget), json)?,
        Command::Compare { before, after } => output!(
            "{}",
            report::compare(&read_report(&before)?, &read_report(&after)?)?
        ),
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let command = Command::parse();
    let worker = std::thread::Builder::new()
        .stack_size(STACK_BYTES)
        .spawn(move || run(command))
        .expect("thread starts");
    match worker.join().expect("run does not panic") {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
        }
    }
}

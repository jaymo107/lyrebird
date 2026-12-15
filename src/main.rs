mod language;
mod matching;
mod report;
mod unit;

use clap::Parser;
use ignore::WalkBuilder;
use language::Language;
use matching::{Group, Match, Matcher, Member, Relation, Tier, statement_groups};
use report::Report;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

macro_rules! output {
    ($($arg:tt)*) => {
        if std::io::Write::write_fmt(&mut std::io::stdout(), format_args!($($arg)*)).is_err() {
            std::process::exit(0);
        }
    };
}

const SKIPPED_DIRECTORIES: [&str; 3] = ["node_modules", "tests", "test"];
const STACK_BYTES: usize = 256 << 20;
const MATCHES_SHOWN: usize = 3;

#[derive(Parser)]
#[command(about = "Find duplicated code")]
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
        /// How loose a match may be
        #[arg(long, value_enum, default_value = "similar")]
        level: Tier,
    },
    /// Is there already something like this?
    Check {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        #[arg(long, default_value = ".")]
        root: PathBuf,
        /// Exit 1 when anything matches
        #[arg(long)]
        fail: bool,
        #[arg(long, value_enum, default_value = "similar")]
        level: Tier,
    },
    /// Did it go down?
    Compare { before: PathBuf, after: PathBuf },
}

struct Corpus {
    files: Vec<String>,
    functions: Vec<unit::Function>,
    blocks: Vec<unit::Block>,
}

fn discover(root: &Path, languages: &[Language]) -> Vec<PathBuf> {
    let dependencies: Vec<&'static str> = languages
        .iter()
        .map(|language| language.dependencies)
        .collect();
    let walk = WalkBuilder::new(root)
        .require_git(false)
        .filter_entry(move |entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let skipped = SKIPPED_DIRECTORIES.contains(&name.as_str())
                || dependencies.contains(&name.as_str());
            entry.depth() == 0 || !skipped
        })
        .build();
    let mut paths: Vec<PathBuf> = walk
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .map(ignore::DirEntry::into_path)
        .filter(|path| language::for_path(languages, path).is_some())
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

fn load(languages: &[Language], root: &Path, extra: &[PathBuf]) -> Corpus {
    let mut paths = discover(root, languages);
    for path in extra {
        if !paths.contains(path) {
            paths.push(path.clone());
        }
    }
    let files = paths
        .iter()
        .map(|path| {
            path.strip_prefix(root)
                .unwrap_or(path)
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let chunk = paths
        .len()
        .div_ceil(std::thread::available_parallelism().map_or(1, usize::from))
        .max(1);
    let parsed: Vec<unit::Parsed> = std::thread::scope(|scope| {
        let handles: Vec<_> = paths
            .chunks(chunk)
            .enumerate()
            .map(|(number, part)| {
                std::thread::Builder::new()
                    .stack_size(STACK_BYTES)
                    .spawn_scoped(scope, move || {
                        part.iter()
                            .enumerate()
                            .map(|(offset, path)| {
                                let language = language::for_path(languages, path)
                                    .expect("paths are chosen by extension");
                                unit::parse(language, &read(path), number * chunk + offset)
                            })
                            .collect::<Vec<_>>()
                    })
                    .expect("thread starts")
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("parsing does not panic"))
            .collect()
    });
    let mut corpus = Corpus {
        files,
        functions: Vec::new(),
        blocks: Vec::new(),
    };
    for file in parsed {
        corpus.functions.extend(file.functions);
        corpus.blocks.extend(file.blocks);
    }
    corpus
}

fn all_groups(corpus: &Corpus, matcher: &Matcher, level: Tier) -> Vec<Group> {
    let (related, mut groups): (Vec<Group>, Vec<Group>) = matcher
        .function_groups(level)
        .into_iter()
        .partition(|g| g.tier == Tier::Related);
    let statements = statement_groups(&corpus.blocks, &corpus.files);
    groups.extend(statements);
    groups.extend(related);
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
    level: Tier,
) -> Result<(), String> {
    let languages = language::all();
    let root = canonical(root)?;
    let corpus = load(&languages, &root, &[]);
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
    let matcher = Matcher::new(&corpus.functions, &corpus.files);
    let build = |level| {
        let mut groups = all_groups(&corpus, &matcher, level);
        report::rank(&mut groups);
        report::drop_repeated(&mut groups);
        if let Some(only) = &only {
            groups.retain(|group| group.members.iter().any(|member| under(&member.path, only)));
        }
        groups
    };
    let groups = build(level);
    let more = level.next().map(|next| {
        (
            next,
            build(next)
                .iter()
                .filter(|group| group.tier == next)
                .count(),
        )
    });
    let mut report = Report {
        root: root.to_string_lossy().into_owned(),
        level,
        files: corpus.files.len(),
        functions: corpus.functions.len(),
        groups,
    };
    if json {
        report
            .groups
            .iter_mut()
            .for_each(|group| report::describe(group, &root, &languages));
        output!(
            "{}\n",
            serde_json::to_string(&report).expect("report serializes")
        );
    } else {
        output!(
            "{}",
            report::text(&mut report, &root, &languages, budget, more)
        );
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
                .ok_or_else(|| format!("{}: no language for this file type", file.display()))?;
            Ok(path)
        })
        .collect::<Result<Vec<PathBuf>, String>>()?;
    let corpus = load(&languages, &root, &queries);
    let query_names: Vec<String> = queries
        .iter()
        .map(|q| {
            q.strip_prefix(&root)
                .unwrap_or(q)
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let matcher = Matcher::new(&corpus.functions, &corpus.files);
    let mut found = false;
    let mut printed: Vec<Member> = Vec::new();
    for (index, function) in corpus.functions.iter().enumerate() {
        if !query_names.contains(&corpus.files[function.file]) {
            continue;
        }
        let mut best: HashMap<usize, Match> = HashMap::new();
        for (other, found) in matcher
            .matches_of(index)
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
        if ranked.is_empty() {
            continue;
        }
        found = true;
        let member = matcher.member(index);
        output!(
            "{}:{}-{} {}\n",
            member.path,
            member.start,
            member.end,
            member.name
        );
        printed.push(member);
        for (other, found) in ranked.into_iter().take(MATCHES_SHOWN) {
            let other = matcher.member(other);
            let label = match (found.tier, found.relation) {
                (Tier::Exact, _) => "exact",
                (Tier::Similar, Relation::Similar) => "similar",
                (Tier::Similar, Relation::Contained) => "contained",
                (Tier::Related, Relation::Similar) => "related",
                (Tier::Related, Relation::Contained) => "related-contained",
            };
            output!(
                "  {label} {:.2} {}:{}-{} {}\n",
                found.score,
                other.path,
                other.start,
                other.end,
                other.name
            );
        }
    }
    let ours = |member: &Member| query_names.contains(&member.path);
    let mut groups = statement_groups(&corpus.blocks, &corpus.files);
    report::rank(&mut groups);
    found |= groups.iter().any(|group| group.members.iter().any(ours));
    report::drop_repeated(&mut groups);
    for group in &groups {
        let (mine, others): (Vec<&Member>, Vec<&Member>) =
            group.members.iter().partition(|member| ours(member));
        let covered = |member: &Member| {
            printed.iter().any(|function| {
                function.path == member.path
                    && function.start <= member.start
                    && member.end <= function.end
            })
        };
        if mine.iter().all(|member| covered(member)) {
            continue;
        }
        let mut out = format!(
            "statements x{}, {} lines each\n",
            group.members.len(),
            group.lines
        );
        report::member_lines(&mut out, &[mine, others].concat(), report::MEMBER_CAP);
        output!("{out}");
    }
    if !found {
        output!("no matches\n");
    }
    Ok(found)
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
            level,
        } => scan(&path, only, (!all).then_some(budget), json, level)?,
        Command::Check {
            files,
            root,
            fail,
            level,
        } => {
            if check(&files, &root, level)? && fail {
                return Ok(ExitCode::from(1));
            }
        }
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

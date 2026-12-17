//! `unused`: functions and methods whose name is written nowhere else in the repository.

use crate::language::{self, Declarations, Declared, DeclaredClass, Language};
use crate::{changed::git, discover, in_parallel, read, unit};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// How much of a file Git reads to decide it is binary.
const SNIFFED: usize = 8000;
/// Larger files are generated. Parsing them for comments costs seconds, and keeping the comments only
/// counts more mentions.
const PARSED_UP_TO: usize = 1 << 20;

#[derive(Serialize)]
pub struct Unused {
    pub path: String,
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub outside: bool,
}

#[derive(Serialize)]
pub struct Found {
    pub library: bool,
    pub items: Vec<Unused>,
}

struct Candidate {
    path: String,
    repo_path: String,
    function: Declared,
    class: Option<usize>,
}

#[derive(Default)]
struct Declaring {
    candidates: Vec<Candidate>,
    classes: Vec<DeclaredClass>,
    strings: HashSet<String>,
    prefixes: HashSet<String>,
}

pub fn find(languages: &[Language], root: &Path) -> Result<Found, String> {
    let top = git(root, &["rev-parse", "--show-toplevel"])?;
    let top = PathBuf::from(String::from_utf8_lossy(&top).trim_end());
    let top = top
        .canonicalize()
        .map_err(|error| format!("cannot read {}: {error}", top.display()))?;
    let declaring = declarations(languages, root, &top);
    let mentions = mentions(languages, &top, &declaring.candidates)?;
    let mut by_name: HashMap<&str, Vec<&DeclaredClass>> = HashMap::new();
    for class in &declaring.classes {
        by_name.entry(&class.name).or_default().push(class);
    }
    let strings: HashSet<String> = declaring.strings.iter().map(|word| key(word)).collect();
    let below = outside_parents(&declaring.classes, &by_name);
    let mut items: Vec<Unused> = declaring
        .candidates
        .iter()
        .filter(|candidate| mentions.get(&key(&candidate.function.name)) == Some(&1))
        .filter(|candidate| !built_with_a_prefix(&candidate.function.name, &declaring.prefixes))
        .filter(|candidate| {
            candidate.class.is_none_or(|class| {
                !may_be_called(
                    &candidate.function,
                    &declaring.classes[class],
                    &by_name,
                    &strings,
                    &below,
                )
            })
        })
        .map(|candidate| item(candidate, &declaring.classes))
        .collect();
    items.sort_by(|a, b| {
        let size = |item: &Unused| item.end - item.start;
        size(b)
            .cmp(&size(a))
            .then_with(|| (&a.path, a.start, &a.name).cmp(&(&b.path, b.start, &b.name)))
    });
    Ok(Found {
        library: language::is_library(&top),
        items,
    })
}

fn item(candidate: &Candidate, classes: &[DeclaredClass]) -> Unused {
    let function = &candidate.function;
    let class = candidate.class.map(|class| &*classes[class].name);
    Unused {
        path: candidate.path.clone(),
        name: match class.filter(|class| !class.is_empty()) {
            Some(class) => format!("{class}::{}", function.name),
            None => function.name.clone(),
        },
        start: function.lines.0,
        end: function.lines.1,
        outside: language::may_be_called_from_outside(&candidate.repo_path),
    }
}

fn declarations(languages: &[Language], root: &Path, top: &Path) -> Declaring {
    let paths = discover(root, languages);
    let relative = |path: &Path, base: &Path| {
        path.strip_prefix(base)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned()
    };
    let found: Vec<Option<(String, String, Declarations)>> = in_parallel(&paths, |_, path| {
        let language =
            language::for_path(languages, path).find(|language| language.declarations.is_some())?;
        let repo_path = relative(path, top);
        let declared = unit::declarations(language, &repo_path, &read(path))?;
        Some((relative(path, root), repo_path, declared))
    });
    let mut all = Declaring::default();
    for (path, repo_path, declared) in found.into_iter().flatten() {
        let first = all.classes.len();
        all.classes.extend(declared.classes);
        all.strings.extend(declared.strings);
        all.prefixes.extend(declared.prefixes);
        all.candidates
            .extend(declared.functions.into_iter().map(|function| Candidate {
                path: path.clone(),
                repo_path: repo_path.clone(),
                class: function.class.map(|class| first + class),
                function,
            }));
    }
    all
}

/// The same word however it is spelled: `user-card`, `user_card` and `UserCard`.
fn key(word: &str) -> String {
    let mut key = String::new();
    write_key(word, &mut key);
    key
}

/// `key` into a buffer that is reused, because it runs on every word of every file.
fn write_key(word: &str, key: &mut String) {
    key.clear();
    key.extend(
        word.chars()
            .filter(|c| !matches!(c, '-' | '_' | '$'))
            .flat_map(char::to_lowercase),
    );
}

/// Every file Git tracks or would add, without the dependencies committed at the top of the
/// repository. `resources/views/vendor` is the project's own.
fn text_files(languages: &[Language], top: &Path) -> Result<Vec<String>, String> {
    let listed = git(
        top,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    let dependency = |name: &str| {
        languages.iter().any(|language| {
            name.strip_prefix(language.dependencies)
                .is_some_and(|rest| rest.starts_with('/'))
        })
    };
    let mut files: Vec<String> = listed
        .split(|byte| *byte == 0)
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .filter(|name| !dependency(name))
        .collect();
    files.sort_unstable();
    files.dedup();
    Ok(files)
}

/// How often each candidate's name is written in any text file, comments aside.
fn mentions(
    languages: &[Language],
    top: &Path,
    candidates: &[Candidate],
) -> Result<HashMap<String, usize>, String> {
    let files = text_files(languages, top)?;
    let wanted: HashSet<String> = candidates
        .iter()
        .map(|candidate| key(&candidate.function.name))
        .collect();
    let counted = in_parallel(&files, |_, name| count(languages, &top.join(name), &wanted));
    let mut total: HashMap<String, usize> = HashMap::new();
    for (name, count) in counted.into_iter().flatten() {
        *total.entry(name.to_string()).or_default() += count;
    }
    Ok(total)
}

fn count<'a>(
    languages: &[Language],
    path: &Path,
    wanted: &'a HashSet<String>,
) -> HashMap<&'a str, usize> {
    let mut counts = HashMap::new();
    if !path.is_file() {
        return counts;
    }
    let mut source = read(path);
    if source.iter().take(SNIFFED).any(|byte| *byte == 0) {
        return counts;
    }
    for language in language::for_path(languages, path) {
        if source.len() <= PARSED_UP_TO && !language.minified(&source) {
            unit::blank_comments(language, &mut source);
        }
    }
    let mut spelling = String::new();
    for word in unit::words(&String::from_utf8_lossy(&source)) {
        let word = word.trim_matches('-');
        let parts = word.contains('-').then(|| word.split('-'));
        for spelled in std::iter::once(word).chain(parts.into_iter().flatten()) {
            write_key(spelled, &mut spelling);
            if let Some(wanted) = wanted.get(&spelling) {
                *counts.entry(wanted.as_str()).or_default() += 1;
            }
        }
    }
    counts
}

/// Whether code outside the repository may call this method without naming it here.
fn may_be_called(
    method: &Declared,
    class: &DeclaredClass,
    by_name: &HashMap<&str, Vec<&DeclaredClass>>,
    strings: &HashSet<String>,
    below: &HashMap<&str, HashSet<&str>>,
) -> bool {
    let hooks = below.get(class.name.as_str());
    let called = language::frameworks::calls(hooks.into_iter().flatten().copied(), &method.name);
    if called && !method.private {
        return true;
    }
    let (family, outside) = ancestors(class, by_name);
    // The table says what the frameworks call. Anybody else may call anything.
    let unknown = outside
        .iter()
        .any(|name| !language::frameworks::knows(name));
    // A dependency calls the methods of its own subclasses without this repository naming them.
    let parents = || class.parents.iter().zip(&class.qualified);
    let subclass = parents().any(|(parent, full)| {
        class.extends.contains(parent) && is_outside(parent, full, class, by_name)
    });
    let accessor = method.accesses.as_ref().is_some_and(|property| {
        family
            .iter()
            .any(|class| class.properties.contains(property))
    });
    let contract = parents()
        .filter(|(name, _)| class.contracts.contains(name))
        .any(|(name, full)| {
            is_outside(name, full, class, by_name)
                || by_name.get(name.as_str()).is_some_and(|found| {
                    found
                        .iter()
                        .any(|found| !ancestors(found, by_name).1.is_empty())
                })
        });
    let outside = !outside.is_empty();
    // A trait's hooks are called as much as those of the class that uses it: `updatedTitle`.
    let reached = outside || hooks.is_some_and(|hooks| !hooks.is_empty());
    unknown && (subclass && !method.private || contract || outside && method.protected)
        || accessor
        || reached && method.outside_hook
        || outside
            && (built_from_string(&method.name, strings)
                || built_around_a_string(&method.name, strings))
}

/// For each class and trait, the parents from outside the repository of everything that is one: a
/// trait's or a base class's hooks depend on what the classes built on it come from.
fn outside_parents<'a>(
    classes: &'a [DeclaredClass],
    by_name: &HashMap<&str, Vec<&'a DeclaredClass>>,
) -> HashMap<&'a str, HashSet<&'a str>> {
    let mut below: HashMap<&str, HashSet<&str>> = HashMap::new();
    for class in classes {
        let (family, outside) = ancestors(class, by_name);
        for member in family {
            below.entry(&member.name).or_default().extend(&outside);
        }
    }
    below
}

/// Whether the repository declares nothing that `class` could mean by `name`, or `full` with its
/// namespace.
fn is_outside(
    name: &str,
    full: &str,
    class: &DeclaredClass,
    by_name: &HashMap<&str, Vec<&DeclaredClass>>,
) -> bool {
    let found = by_name.get(name);
    // A namespace, or a framework's name, says which type is meant: the app may have a `Command`
    // of its own beside Laravel's.
    if full.contains('\\') || language::frameworks::knows(full) {
        return !found.is_some_and(|found| found.iter().any(|found| found.full_name == full));
    }
    // A class extending the only one of its own name is extending somebody else's.
    found.is_none_or(|found| name == class.name && found.len() == 1)
}

/// The class and what it extends, implements and uses, and the full names of those not declared here.
fn ancestors<'a>(
    class: &'a DeclaredClass,
    by_name: &HashMap<&str, Vec<&'a DeclaredClass>>,
) -> (Vec<&'a DeclaredClass>, Vec<&'a str>) {
    let mut seen = HashSet::new();
    let mut family = vec![class];
    let mut outside = Vec::new();
    let mut next = 0;
    while let Some(&class) = family.get(next) {
        next += 1;
        for (parent, full) in class.parents.iter().zip(&class.qualified) {
            if is_outside(parent, full, class, by_name) {
                outside.push(full.as_str());
            }
            if seen.insert(parent) {
                family.extend(by_name.get(parent.as_str()).into_iter().flatten());
            }
        }
    }
    (family, outside)
}

fn built_with_a_prefix(name: &str, prefixes: &HashSet<String>) -> bool {
    prefixes.iter().any(|prefix| {
        name.strip_prefix(prefix.as_str())
            .is_some_and(|rest| prefix.ends_with('_') || rest.starts_with(char::is_uppercase))
    })
}

/// Backpack makes `getSMSForm` out of an operation called `'SMS'`, however short.
fn built_around_a_string(name: &str, strings: &HashSet<String>) -> bool {
    name.strip_prefix("get")
        .or_else(|| name.strip_prefix("post"))
        .and_then(|rest| rest.strip_suffix("Form"))
        .is_some_and(|word| strings.contains(&key(word)))
}

/// `'export'` next to `exportCsv`: something may put the rest of the name on at run time.
fn built_from_string(name: &str, strings: &HashSet<String>) -> bool {
    let starts: Vec<usize> = name
        .char_indices()
        .filter(|(at, c)| *at > 0 && c.is_uppercase())
        .map(|(at, _)| at)
        .collect();
    let (Some(&second), Some(&last)) = (starts.first(), starts.last()) else {
        return false;
    };
    let middle = (second < last).then(|| &name[second..last]);
    [Some(&name[second..]), Some(&name[..last]), middle]
        .into_iter()
        .flatten()
        .any(|part| part.len() > 3 && strings.contains(&key(part)))
}

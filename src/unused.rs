//! `unused`: classes, functions and methods whose name is written nowhere else in the repository.

mod parameters;

use crate::language::{
    self, Calls, Declarations, Declared, DeclaredClass, Language, Signature, Vendor,
};
use crate::{changed::git, discover, in_parallel, on_threads, read, report, unit};
use ignore::WalkBuilder;
use serde::Serialize;
use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// How much of a file Git reads to decide it is binary.
const SNIFFED: usize = 8000;
/// Larger files are generated. Parsing them for comments costs seconds, and keeping the comments only
/// counts more mentions.
const PARSED_UP_TO: usize = 1 << 20;
/// More threads than this opening `vendor/`'s small files at once mostly wait on each other.
const READERS: usize = 4;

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
    pub parameters: Vec<SameValue>,
}

pub use parameters::SameValue;

struct Candidate {
    path: String,
    repo_path: String,
    function: Declared,
    class: Option<usize>,
}

/// A function whose parameters are checked, and where it is.
struct Located {
    path: String,
    repo_path: String,
    signature: Signature,
    /// Its file calls something by a name it builds.
    dynamic: bool,
    /// Without a matching candidate, something excused it.
    every_function: bool,
}

#[derive(Default)]
struct Declaring {
    candidates: Vec<Candidate>,
    classes: Vec<DeclaredClass>,
    /// Where each class is, as a path from the folder asked about and from the repository.
    class_paths: Vec<(String, String)>,
    searched: HashSet<String>,
    loaded: HashSet<String>,
    /// Components some script names by their file, as keys.
    imported: HashSet<String>,
    /// The words of `built`, as keys.
    built: HashSet<String>,
    strings: HashSet<String>,
    prefixes: HashSet<String>,
    registered: HashSet<String>,
    /// Built endings from files that call by a built name.
    endings: HashSet<String>,
    /// Files already parsed, by their path from the repository, with comments blanked for counting.
    blanked: HashMap<String, Vec<u8>>,
    /// Each module a script imports, with the file that does.
    sources: Vec<(String, String)>,
    signatures: Vec<Located>,
    /// How many functions without a body, or that could not be read, are declared by each name's key.
    bodiless: HashMap<String, usize>,
    /// Every call, by the key of what it calls.
    calls: HashMap<String, Calls>,
    /// How often each name's key is written in an import or an export list.
    specified: HashMap<String, usize>,
}

fn repository(root: &Path) -> Result<PathBuf, String> {
    let top = git(root, &["rev-parse", "--show-toplevel"])?;
    let top = PathBuf::from(String::from_utf8_lossy(&top).trim_end());
    top.canonicalize()
        .map_err(|error| format!("cannot read {}: {error}", top.display()))
}

/// What `scan` marks: nothing outside Git, and nothing in a library, so neither is read for it.
pub fn to_mark(languages: &[Language], root: &Path) -> Vec<Unused> {
    match repository(root) {
        Ok(top) if !language::is_library(&top) => {
            find(languages, root, false).map_or_else(|_| Vec::new(), |found| found.items)
        }
        _ => Vec::new(),
    }
}

/// `parameters` also reads every function and call, for the list of parameters.
pub fn find(languages: &[Language], root: &Path, parameters: bool) -> Result<Found, String> {
    let top = repository(root)?;
    let declaring = declarations(languages, root, &top, parameters);
    let built_on = declaring
        .classes
        .iter()
        .flat_map(|class| class.qualified.iter().cloned());
    let mut vendor = dependencies(languages, &top, built_on.collect());
    vendor.register(declaring.registered.iter().cloned());
    let (mentions, signature_mentions) = mentions(languages, &top, &declaring, &vendor)?;
    let mut by_name: HashMap<&str, Vec<&DeclaredClass>> = HashMap::new();
    for class in &declaring.classes {
        by_name.entry(&class.name).or_default().push(class);
    }
    let strings: HashSet<String> = declaring.strings.iter().map(|word| key(word)).collect();
    let by_convention = found_by_convention(&declaring.classes, &mentions);
    let below = outside_parents(&declaring.classes, &by_name);
    let written = |stem: &str| mentions.contains_key(&key(stem));
    let dead: HashSet<usize> = (0..declaring.classes.len())
        .filter(|&at| {
            let class = &declaring.classes[at];
            class.listable.is_some()
                && mentions.get(&key(&class.name)).copied().unwrap_or(0)
                    == usize::from(!class.named_by_file)
                && !under_any(&declaring.class_paths[at].1, &declaring.searched)
                && !(class.named_by_file && loaded_unnamed(&declaring, at))
                && ancestors(class, &by_name)
                    .1
                    .iter()
                    .all(|name| vendor.knows(name))
                && !family(class).any(|parent| by_convention.contains(parent))
                && !looked_for(class, &by_name, &vendor)
                && !vendor.builds(above(class, &by_name), &class.name, true, written)
                && !ancestors(class, &by_name)
                    .0
                    .iter()
                    .skip(1)
                    .any(|above| above.attributed)
        })
        .collect();
    let (reached, whole) = imported_modules(&declaring.sources);
    let mut packages = Packages::new(&top);
    let mut quiet = BTreeSet::new();
    let mut items: Vec<Unused> = declaring
        .candidates
        .iter()
        // A dead class is one item, methods and all.
        .filter(|candidate| candidate.class.is_none_or(|class| !dead.contains(&class)))
        .filter(|candidate| mentions.get(&key(&candidate.function.name)) == Some(&1))
        .filter(|candidate| !built_with_a_prefix(&candidate.function.name, &declaring.prefixes))
        .filter(|candidate| {
            !built_with_an_ending(&candidate.function.name, &declaring.endings, written)
        })
        .filter(|candidate| {
            candidate.class.is_none_or(|class| {
                !may_be_called(
                    &candidate.function,
                    &declaring.classes[class],
                    &by_name,
                    &strings,
                    &below,
                    (&vendor, &mentions),
                )
            })
        })
        .filter(|candidate| {
            if !candidate.function.exported {
                return true;
            }
            let imported = reached.has(&candidate.repo_path) && !whole.has(&candidate.repo_path);
            match (imported, packages.published(&candidate.repo_path)) {
                (false, _) => false,
                (true, None) => true,
                (true, Some(folder)) => {
                    quiet.insert(folder);
                    false
                }
            }
        })
        .map(|candidate| item(candidate, &declaring.classes))
        .collect();
    if !quiet.is_empty() {
        let packages = match quiet.len() {
            1 => "package".to_string(),
            _ => "packages".to_string(),
        };
        eprintln!(
            "warning: TypeScript and JavaScript exports left out in {} published {packages}: their package.json says what others import (exports, module, types or main), so code outside this repository may use them",
            quiet.len()
        );
    }
    let (imported, components) = imported_components(&declaring);
    let trusted = imported * 4 >= components * 3;
    let unnamed = dead
        .iter()
        .filter(|&&at| declaring.classes[at].named_by_file);
    if !trusted && unnamed.count() > 0 {
        eprintln!(
            "warning: Vue components left out: only {imported} of {components} are imported by file name, so the rest are found some other way, such as auto-imports or routes from folders"
        );
    }
    let listed = dead
        .iter()
        .filter(|&&at| trusted || !declaring.classes[at].named_by_file);
    items.extend(listed.filter_map(|&at| class_item(&declaring, at)));
    items.sort_by(|a, b| {
        let size = |item: &Unused| item.end - item.start;
        size(b)
            .cmp(&size(a))
            .then_with(|| (&a.path, a.start, &a.name).cmp(&(&b.path, b.start, &b.name)))
    });
    let library = language::is_library(&top);
    let parameters = match library {
        true => Vec::new(),
        false => parameters::same_values(&declaring, &signature_mentions, written, |candidate| {
            let exported = candidate.function.exported
                && (whole.has(&candidate.repo_path)
                    || packages.published(&candidate.repo_path).is_some());
            exported
                || candidate.class.is_some_and(|class| {
                    may_be_called(
                        &candidate.function,
                        &declaring.classes[class],
                        &by_name,
                        &strings,
                        &below,
                        (&vendor, &mentions),
                    )
                })
        }),
    };
    Ok(Found {
        library,
        items,
        parameters,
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

fn class_item(declaring: &Declaring, at: usize) -> Option<Unused> {
    let class = &declaring.classes[at];
    let (kind, lines) = class.listable?;
    let (path, repo_path) = &declaring.class_paths[at];
    Some(Unused {
        path: path.clone(),
        name: format!("{kind} {}", class.name),
        start: lines.0,
        end: lines.1,
        outside: language::may_be_called_from_outside(repo_path),
    })
}

/// What this class builds on, by full name: the app's own and the installed ones.
fn above<'a>(
    class: &'a DeclaredClass,
    by_name: &HashMap<&str, Vec<&'a DeclaredClass>>,
) -> Vec<&'a str> {
    let (family, outside) = ancestors(class, by_name);
    family
        .iter()
        .flat_map(|class| class.qualified.iter().map(String::as_str))
        .chain(outside)
        .collect()
}

/// Whether something looks for the subclasses of what this class builds on, without naming it.
fn looked_for(
    class: &DeclaredClass,
    by_name: &HashMap<&str, Vec<&DeclaredClass>>,
    vendor: &Vendor,
) -> bool {
    let declared = |name: &str| {
        by_name
            .get(name.rsplit('\\').next().unwrap_or(name))
            .is_some_and(|found| found.iter().any(|found| found.full_name == name))
    };
    vendor.registers(above(class, by_name), declared)
}

fn family(class: &DeclaredClass) -> impl Iterator<Item = &str> {
    class
        .extends
        .iter()
        .chain(&class.contracts)
        .map(String::as_str)
}

/// Parents whose children are nearly all never named: something finds them without naming them.
fn found_by_convention<'a>(
    classes: &'a [DeclaredClass],
    mentions: &HashMap<String, usize>,
) -> HashSet<&'a str> {
    // (never named, all)
    let mut families: HashMap<&str, (usize, usize)> = HashMap::new();
    for class in classes.iter().filter(|class| !class.name.is_empty()) {
        let unnamed = mentions.get(&key(&class.name)) == Some(&1);
        for parent in family(class) {
            let counts = families.entry(parent).or_default();
            counts.0 += usize::from(unnamed);
            counts.1 += 1;
        }
    }
    families
        .into_iter()
        .filter(|&(_, (unnamed, all))| unnamed >= 5 && unnamed * 5 >= all * 4)
        .map(|(parent, _)| parent)
        .collect()
}

/// Of the components the scripts do not load by a folder or a built name, how many some script
/// imports by file. Where most are not, something else finds them, such as auto-imports or routes
/// from folders, so an unnamed one may still be used.
fn imported_components(declaring: &Declaring) -> (usize, usize) {
    let components: Vec<&DeclaredClass> = (0..declaring.classes.len())
        .filter(|&at| declaring.classes[at].named_by_file && !loaded_unnamed(declaring, at))
        .map(|at| &declaring.classes[at])
        .collect();
    let imported = components
        .iter()
        .filter(|class| declaring.imported.contains(&key(&class.name)))
        .count();
    (imported, components.len())
}

/// A component a script may load without writing its name. Scripts load only components, so
/// these never excuse a class.
fn loaded_unnamed(declaring: &Declaring, at: usize) -> bool {
    declaring.loaded.contains("")
        || under_any(&declaring.class_paths[at].1, &declaring.loaded)
        || built_around(&declaring.classes[at].name, &declaring.built)
}

/// A name that starts or ends with a word some file joins to a computed part: `TextFieldtype` for
/// `` `${kind}-fieldtype` ``.
fn built_around(name: &str, built: &HashSet<String>) -> bool {
    let name = key(name);
    built
        .iter()
        .any(|part| name.starts_with(part.as_str()) || name.ends_with(part.as_str()))
}

fn under_any(path: &str, folders: &HashSet<String>) -> bool {
    let own = path.rsplit_once('/').map_or("", |split| split.0);
    let own = format!("/{}/", own.to_lowercase());
    folders
        .iter()
        .any(|folder| own.contains(&format!("/{folder}/")))
}

/// The modules scripts import, as the files they reach and the files they read as a whole. A file
/// read as a whole reads everything behind its `export *` too.
fn imported_modules(sources: &[(String, String)]) -> (Modules, Modules) {
    let (mut reached, mut whole) = (Modules::default(), Modules::default());
    let mut forwards = Vec::new();
    for (importer, specifier) in sources {
        if let Some(specifier) = specifier.strip_prefix(language::WHOLE) {
            whole.add(importer, specifier);
        } else if let Some(specifier) = specifier.strip_prefix(language::FORWARD) {
            forwards.push((importer, specifier));
        } else {
            reached.add(importer, specifier);
        }
    }
    loop {
        let known = whole.len();
        for (importer, specifier) in &forwards {
            if whole.has(importer) {
                whole.add(importer, specifier);
            }
        }
        if whole.len() == known {
            return (reached, whole);
        }
    }
}

/// Files that scripts import, as paths from the repository without their extension.
#[derive(Default)]
struct Modules {
    /// Written as a path from the importing file.
    exact: HashSet<String>,
    /// Written from an alias or a package, which may stand for any folder: only its end is known.
    tails: HashSet<String>,
}

impl Modules {
    fn add(&mut self, importer: &str, specifier: &str) {
        let specifier = without_script_extension(specifier);
        if specifier.starts_with('.') {
            let folder = importer.rsplit_once('/').map_or("", |split| split.0);
            self.exact.extend(joined(folder, specifier));
        } else if let Some((_, tail)) = specifier.split_once('/') {
            self.tails.insert(tail.trim_end_matches('/').to_string());
        }
    }

    fn len(&self) -> usize {
        self.exact.len() + self.tails.len()
    }

    fn has(&self, path: &str) -> bool {
        let stem = without_script_extension(path);
        let folder = stem.strip_suffix("/index");
        [Some(stem), folder].into_iter().flatten().any(|form| {
            let ends =
                std::iter::once(form).chain(form.match_indices('/').map(|(at, _)| &form[at + 1..]));
            self.exact.contains(form) || { ends }.any(|end| self.tails.contains(end))
        })
    }
}

fn without_script_extension(path: &str) -> &str {
    match path.rsplit_once('.') {
        Some((stem, "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs")) => stem,
        _ => path,
    }
}

/// `specifier`, a relative path, from `folder`.
fn joined(folder: &str, specifier: &str) -> Option<String> {
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for part in specifier.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Whether the nearest `package.json` above a file is for a package others install.
struct Packages<'a> {
    top: &'a Path,
    /// Each folder, and the folder of the published package it is in.
    folders: HashMap<String, Option<String>>,
}

impl<'a> Packages<'a> {
    fn new(top: &'a Path) -> Self {
        Packages {
            top,
            folders: HashMap::new(),
        }
    }

    fn published(&mut self, repo_path: &str) -> Option<String> {
        let folder = repo_path.rsplit_once('/').map_or("", |split| split.0);
        self.published_at(folder)
    }

    fn published_at(&mut self, folder: &str) -> Option<String> {
        if let Some(known) = self.folders.get(folder) {
            return known.clone();
        }
        let found = match std::fs::read(self.top.join(folder).join("package.json")) {
            Ok(manifest) => language::is_published(&manifest).then(|| folder.to_string()),
            Err(_) if folder.is_empty() => None,
            Err(_) => self.published_at(folder.rsplit_once('/').map_or("", |split| split.0)),
        };
        self.folders.insert(folder.to_string(), found.clone());
        found
    }
}

fn declarations(languages: &[Language], root: &Path, top: &Path, with_calls: bool) -> Declaring {
    let generated = language::apart::generator_folder(top);
    let paths = discover(root, languages);
    let relative = |path: &Path, base: &Path| {
        path.strip_prefix(base)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned()
    };
    let found = in_parallel(&paths, |_, path| {
        let language =
            language::for_path(languages, path).find(|language| language.declarations.is_some())?;
        let repo_path = relative(path, top);
        let mut source = read(path);
        // Before `declarations_and_blank` removes the comment a header is.
        let apart =
            language::apart::reason(top, &top.join(&repo_path), &source, generated.as_deref())
                .is_some();
        // Only where this is all `count` would do to the file itself. An empty one may be
        // unreadable, which `count` should report as well.
        let countable = language::for_path(languages, path).count() == 1
            && !source.is_empty()
            && !binary(&source)
            && parsed_for_comments(language, &source);
        let mut declared = match countable {
            true => unit::declarations_and_blank(language, &repo_path, &mut source, with_calls)?,
            false => unit::declarations(language, &repo_path, &source, with_calls)?,
        };
        if apart {
            declared.functions.retain(|function| !function.exported);
            declared.seen = Default::default();
        }
        let blanked = countable.then_some(source);
        Some((relative(path, root), repo_path, declared, blanked))
    });
    let mut all = Declaring::default();
    for (path, repo_path, declared, blanked) in found.into_iter().flatten() {
        all.blanked
            .extend(blanked.map(|source| (repo_path.clone(), source)));
        let first = all.classes.len();
        all.class_paths.extend(
            declared
                .classes
                .iter()
                .map(|_| (path.clone(), repo_path.clone())),
        );
        all.sources.extend(
            declared
                .sources
                .into_iter()
                .map(|specifier| (repo_path.clone(), specifier)),
        );
        all.classes.extend(declared.classes);
        all.searched.extend(declared.searched);
        all.loaded.extend(declared.loaded);
        all.imported
            .extend(declared.imported.iter().map(|name| key(name)));
        all.built
            .extend(declared.built.iter().map(|word| key(word)));
        let seen = declared.seen;
        for name in seen.bodiless {
            *all.bodiless.entry(key(&name)).or_default() += 1;
        }
        for name in seen.specified {
            *all.specified.entry(key(&name)).or_default() += 1;
        }
        for (name, calls) in seen.calls {
            match all.calls.entry(key(&name)) {
                Entry::Occupied(known) => known.into_mut().merge(calls),
                Entry::Vacant(empty) => {
                    empty.insert(calls);
                }
            }
        }
        all.signatures
            .extend(seen.signatures.into_iter().map(|signature| Located {
                path: path.clone(),
                repo_path: repo_path.clone(),
                signature,
                dynamic: declared.dynamic,
                every_function: seen.every_function,
            }));
        all.strings.extend(declared.strings);
        all.prefixes.extend(declared.prefixes);
        all.registered.extend(declared.registered);
        if declared.dynamic {
            all.endings.extend(declared.endings);
        }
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
    let installed = language::composer_folder(top);
    let installed = installed.strip_prefix(top).unwrap_or(&installed);
    let dependency = |name: &str| {
        languages.iter().any(|language| {
            name.strip_prefix(language.dependencies)
                .is_some_and(|rest| rest.starts_with('/'))
        }) || Path::new(name).starts_with(installed)
    };
    let mut files: Vec<String> = listed
        .split(|byte| *byte == 0)
        .map(|name| String::from_utf8_lossy(name).into_owned())
        // A note on why a group was dismissed refers to nothing.
        .filter(|name| !dependency(name) && !name.ends_with(report::DISMISSED))
        .collect();
    files.sort_unstable();
    files.dedup();
    Ok(files)
}

/// What the installed dependencies declare about `wanted` types, and about everything those build on.
/// Without them nothing is known about what builds on them. Only the packages these lead to are
/// parsed, because an application's `vendor/` is mostly code it never builds on.
fn dependencies(languages: &[Language], top: &Path, mut wanted: Vec<String>) -> Vendor {
    // Each file, how to read it, and the package it is from.
    let mut files: Vec<(PathBuf, &Language, String)> = Vec::new();
    for language in languages
        .iter()
        .filter(|language| language.declarations.is_some() && language.dependencies == "vendor")
    {
        let folder = language::composer_folder(top);
        let walk = WalkBuilder::new(&folder)
            .standard_filters(false)
            .filter_entry(|entry| {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                entry.depth() == 0 || !crate::SKIPPED_DIRECTORIES.contains(&name.as_str())
            })
            .build();
        let paths = walk
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
            .map(ignore::DirEntry::into_path);
        for path in paths {
            let Some(found) =
                language::for_path(languages, &path).find(|found| found.id == language.id)
            else {
                continue;
            };
            let Ok(inside) = path.strip_prefix(&folder) else {
                continue;
            };
            let parts: Vec<_> = inside
                .iter()
                .take(2)
                .map(|part| part.to_string_lossy())
                .collect();
            files.push((path.clone(), found, parts.join("/")));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let outlines = on_threads(READERS, &files, |_, (path, ..)| {
        let source = read(path);
        // Larger files are data, such as a language detector's tables.
        (source.len() <= PARSED_UP_TO).then(|| language::outline(&source))
    });

    let mut declaring: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut in_package: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut queue: Vec<usize> = Vec::new();
    let mut queued = vec![false; files.len()];
    for (at, ((_, _, package), outline)) in files.iter().zip(&outlines).enumerate() {
        let Some(outline) = outline else {
            queued[at] = true;
            continue;
        };
        for name in &outline.types {
            declaring.entry(name).or_default().push(at);
        }
        in_package.entry(package).or_default().push(at);
        if outline.looks {
            queue.push(at);
        }
    }

    let mut parsed: Vec<Option<Declarations>> = files.iter().map(|_| None).collect();
    let mut seen = HashSet::new();
    // Each full name's parents, and the files that declare it.
    let mut types: HashMap<String, (Vec<String>, Vec<usize>)> = HashMap::new();
    loop {
        wanted.retain(|name| seen.insert(name.clone()));
        for name in &wanted {
            let short = name.rsplit('\\').next().unwrap_or(name);
            queue.extend(declaring.get(short).into_iter().flatten());
        }
        queue.retain(|&at| !std::mem::replace(&mut queued[at], true));
        if wanted.is_empty() && queue.is_empty() {
            break;
        }
        let read_now = in_parallel(&queue, |_, &at| {
            let (path, language, _) = &files[at];
            unit::declarations(language, &path.to_string_lossy(), &read(path), false)
        });
        for (at, found) in queue.drain(..).zip(read_now) {
            for class in found.iter().flat_map(|declared| &declared.classes) {
                let (parents, declared_in) = types.entry(class.full_name.clone()).or_default();
                parents.extend(class.qualified.iter().cloned());
                declared_in.push(at);
            }
            parsed[at] = found;
        }
        let mut next = Vec::new();
        for name in &wanted {
            let Some((parents, declared_in)) = types.get(name) else {
                continue;
            };
            let namespace = name.rsplit_once('\\').map(|split| split.0);
            for parent in parents {
                // `Vendor::resolve` reads a bare parent as one from the same namespace first.
                if let Some(namespace) = namespace.filter(|_| !parent.contains('\\')) {
                    next.push(format!("{namespace}\\{parent}"));
                }
                next.push(parent.clone());
            }
            // What a package calls is read from all of its files.
            for &at in declared_in {
                queue.extend(in_package.get(files[at].2.as_str()).into_iter().flatten());
            }
        }
        wanted = next;
    }

    let mut vendor = Vendor::default();
    for ((_, _, package), declared) in files.iter().zip(parsed) {
        if let Some(declared) = declared {
            vendor.add(package, declared);
        }
    }
    vendor.resolve();
    vendor
}

type Counts = HashMap<String, usize>;

/// How often each candidate's and class's name is written in any text file, comments aside, and the
/// same for the names of the functions whose parameters are checked.
fn mentions(
    languages: &[Language],
    top: &Path,
    declaring: &Declaring,
    vendor: &Vendor,
) -> Result<(Counts, Counts), String> {
    let files = text_files(languages, top)?;
    let classes = declaring.classes.iter().map(|class| &class.name);
    let methods = declaring
        .candidates
        .iter()
        .map(|candidate| (&candidate.function.name, false));
    let names: Vec<(&String, bool)> = methods.chain(classes.map(|name| (name, true))).collect();
    let stems = names.iter().flat_map(|&(name, class)| {
        let built = declaring
            .endings
            .iter()
            .filter_map(|ending| without_ending(name, ending));
        vendor.stems(name, class).chain(built)
    });
    let mut wanted: HashSet<String> = names
        .iter()
        .map(|(name, _)| key(name))
        .chain(stems.map(key))
        .chain(conventional(&names))
        .collect();
    // Counted for the parameter check only: the names already wanted must not change.
    let signature_keys: HashSet<String> = declaring
        .signatures
        .iter()
        .map(|located| key(&located.signature.name))
        .collect();
    let added: Vec<String> = signature_keys
        .iter()
        .filter(|name| !wanted.contains(*name))
        .cloned()
        .collect();
    wanted.extend(added.iter().cloned());
    let mut accessors: HashMap<String, Vec<String>> = HashMap::new();
    for (name, class) in &names {
        if let Some(property) = property_of(name).filter(|_| !class) {
            accessors.entry(key(property)).or_default().push(key(name));
        }
    }
    let counted = in_parallel(&files, |_, name| {
        let path = top.join(name);
        let source = match declaring.blanked.get(name) {
            Some(blanked) => Cow::Borrowed(blanked),
            None => Cow::Owned(without_comments(languages, &path)?),
        };
        Some(count(&path, &source, &wanted, &accessors))
    });
    let mut total: HashMap<String, usize> = HashMap::new();
    for (name, count) in counted.into_iter().flatten().flatten() {
        *total.entry(name.to_string()).or_default() += count;
    }
    let of_signatures = signature_keys
        .iter()
        .filter_map(|name| Some((name.clone(), *total.get(name)?)))
        .collect();
    for name in &added {
        total.remove(name);
    }
    Ok((total, of_signatures))
}

fn binary(source: &[u8]) -> bool {
    source.iter().take(SNIFFED).any(|byte| *byte == 0)
}

fn parsed_for_comments(language: &Language, source: &[u8]) -> bool {
    source.len() <= PARSED_UP_TO && !language.minified(source)
}

/// The file as it is counted, unless it is not text.
fn without_comments(languages: &[Language], path: &Path) -> Option<Vec<u8>> {
    if !path.is_file() {
        return None;
    }
    let mut source = read(path);
    if binary(&source) {
        return None;
    }
    for language in language::for_path(languages, path) {
        if parsed_for_comments(language, &source) {
            unit::blank_comments(language, &mut source);
        }
    }
    Some(source)
}

fn count<'a>(
    path: &Path,
    source: &[u8],
    wanted: &'a HashSet<String>,
    accessors: &HashMap<String, Vec<String>>,
) -> HashMap<&'a str, usize> {
    let mut counts = HashMap::new();
    let mut spelling = String::new();
    let text = String::from_utf8_lossy(source);
    let is_template = path
        .extension()
        .is_some_and(|extension| extension == "twig");
    for name in language::named_in_config(&path.to_string_lossy(), &text) {
        write_key(&name, &mut spelling);
        if let Some(wanted) = wanted.get(&spelling) {
            *counts.entry(wanted.as_str()).or_default() += 1;
        }
    }
    for word in unit::words(&text) {
        let word = word.trim_matches('-');
        let parts = word.contains('-').then(|| word.split('-'));
        // `<x-alert-box>` is the Blade component `AlertBox`.
        let component = word.strip_prefix("x-");
        for spelled in std::iter::once(word)
            .chain(component)
            .chain(parts.into_iter().flatten())
        {
            write_key(spelled, &mut spelling);
            if let Some(wanted) = wanted.get(&spelling) {
                *counts.entry(wanted.as_str()).or_default() += 1;
            }
        }
    }
    for arrow in ["->", "::"] {
        for segment in text.split(arrow).skip(1) {
            if let Some(wanted) = wanted.get(&accessed(leading_name(segment))) {
                *counts.entry(wanted.as_str()).or_default() += 1;
            }
        }
    }
    if is_template {
        // `cart.itemCount` in a template calls `getItemCount`.
        for segment in text.split('.').skip(1) {
            write_key(leading_name(segment), &mut spelling);
            for method in accessors.get(&spelling).into_iter().flatten() {
                if let Some(method) = wanted.get(method) {
                    *counts.entry(method.as_str()).or_default() += 1;
                }
            }
        }
    }
    counts
}

/// The name `text` starts with.
fn leading_name(text: &str) -> &str {
    let end = text
        .find(|c: char| !c.is_alphanumeric() && c != '_')
        .unwrap_or(text.len());
    &text[..end]
}

/// How a name read through `->` or `::` is counted, apart from the word on its own.
fn accessed(name: &str) -> String {
    format!("->{}", key(name))
}

/// What to count as accessed: the inner names of each name, but not one the repository declares
/// itself, because `$users->deletePhoto()` calls that method and not `actionDeletePhoto`.
fn conventional<'a>(names: &'a [(&String, bool)]) -> impl Iterator<Item = String> + 'a {
    let declared: HashSet<String> = names.iter().map(|(name, _)| key(name)).collect();
    names
        .iter()
        .flat_map(|(name, _)| inner_names(name))
        // `->to` and `::on` are read everywhere.
        .filter(move |inner| inner.len() > 3 && !declared.contains(&key(inner)))
        .map(accessed)
}

/// Whether code outside the repository may call this method without naming it here.
fn may_be_called(
    method: &Declared,
    class: &DeclaredClass,
    by_name: &HashMap<&str, Vec<&DeclaredClass>>,
    strings: &HashSet<String>,
    below: &HashMap<&str, HashSet<&str>>,
    (vendor, mentions): (&Vendor, &HashMap<String, usize>),
) -> bool {
    let hooks = below.get(class.name.as_str());
    let types = || hooks.into_iter().flatten().copied();
    let written = |stem: &str| mentions.contains_key(&key(stem));
    // `mountSendsMail` in `trait SendsMail`: a hook with the trait's own name on the end.
    let hook = class
        .is_trait
        .then(|| method.name.strip_suffix(class.name.as_str()))
        .flatten()
        .filter(|hook| !hook.is_empty());
    let named = vendor.asks_for(types(), &method.name)
        || hook.is_some_and(|hook| vendor.asks_for(types(), hook))
        || vendor.builds(types(), &method.name, false, written);
    if vendor.calls(types(), &method.name) || named && !method.private {
        return true;
    }
    let (family, outside) = ancestors(class, by_name);
    // The installed dependencies say what is called. Anybody else may call anything.
    let unknown = outside.iter().any(|name| !vendor.knows(name));
    // What a trait's users are built on says who calls the trait's methods.
    let users_unknown = class.is_trait && types().any(|name| !vendor.knows(name));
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
    users_unknown && !method.private
        || unknown && (subclass && !method.private || contract || outside && method.protected)
        || !method.private && named_after_unread_trait(&method.name, class, by_name, vendor)
        // Further down, only a name built around an accessed one: leaving every method of such a class
        // alone hid far more dead code than it cleared false marks.
        || unknown
            && !method.private
            && extends_outside(class, by_name)
            && inner_names(&method.name).any(|name| mentions.contains_key(&accessed(name)))
        || accessor
        || outside
            && (built_from_string(&method.name, strings)
                || built_around_a_string(&method.name, strings))
}

/// Whether `class` extends an outside class, itself or through the app's own base classes. Traits and
/// interfaces do not pass this on: following theirs would hide dead code.
fn extends_outside<'a>(
    class: &'a DeclaredClass,
    by_name: &HashMap<&str, Vec<&'a DeclaredClass>>,
) -> bool {
    let mut seen = HashSet::new();
    let mut next = vec![class];
    while let Some(class) = next.pop() {
        let extended = class
            .parents
            .iter()
            .zip(&class.qualified)
            .filter(|(name, _)| class.extends.contains(name));
        for (name, full) in extended {
            if is_outside(name, full, class, by_name) {
                return true;
            }
            if seen.insert(full) {
                let found = by_name.get(name.as_str()).into_iter().flatten();
                next.extend(found.filter(|found| !full.contains('\\') || found.full_name == *full));
            }
        }
    }
    false
}

/// Whether a trait that is neither declared nor installed, used here or by one of the app's own traits,
/// shares a word with the method, as `Searchable` does with `shouldBeSearchable`. Leaving every method
/// of such a class alone hid as much dead code as it cleared false marks.
fn named_after_unread_trait<'a>(
    method: &str,
    class: &'a DeclaredClass,
    by_name: &HashMap<&str, Vec<&'a DeclaredClass>>,
    vendor: &Vendor,
) -> bool {
    let method = words(method);
    let mut seen = HashSet::new();
    let mut next = vec![class];
    while let Some(class) = next.pop() {
        let traits = class
            .parents
            .iter()
            .zip(&class.qualified)
            .filter(|(name, _)| !class.extends.contains(name) && !class.contracts.contains(name));
        for (name, full) in traits {
            if is_outside(name, full, class, by_name) {
                if !vendor.knows(full) && !method.is_disjoint(&words(name)) {
                    return true;
                }
            } else if seen.insert(name) {
                next.extend(by_name.get(name.as_str()).into_iter().flatten());
            }
        }
    }
    false
}

/// The words of a name that say what it is about, plurals cut: `send` and `reset` in `sendResetLink`.
fn words(name: &str) -> HashSet<String> {
    let mut spaced = String::new();
    for c in name.chars() {
        if c.is_uppercase() {
            spaced.push(' ');
        }
        spaced.extend(c.to_lowercase());
    }
    spaced
        .split([' ', '_'])
        .filter(|word| word.len() >= 4 && !matches!(*word, "trait" | "with"))
        .map(|word| word.trim_end_matches('s').to_string())
        .collect()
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
    // A namespace says which type is meant: the app may have a `Command` of its own beside Laravel's.
    if full.contains('\\') {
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

/// `ItemCount` in `getItemCount`: the property a template reads by writing `item.itemCount`.
fn property_of(name: &str) -> Option<&str> {
    ["get", "is", "has"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .filter(|rest| rest.starts_with(char::is_uppercase))
}

/// What `name` is without `ending`, however PHP spells it.
fn without_ending<'a>(name: &'a str, ending: &str) -> Option<&'a str> {
    let at = name.len().checked_sub(ending.len()).filter(|&at| at > 0)?;
    (ending.len() >= 4 && name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(ending))
        .then(|| &name[..at])
}

fn built_with_an_ending(
    name: &str,
    endings: &HashSet<String>,
    written: impl Fn(&str) -> bool,
) -> bool {
    endings
        .iter()
        .filter_map(|ending| without_ending(name, ending))
        .any(written)
}

fn built_with_a_prefix(name: &str, prefixes: &HashSet<String>) -> bool {
    prefixes
        .iter()
        .any(|prefix| language::stem(name, prefix).is_some())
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
    let without_last = word_starts(name).last().map(|at| &name[..at]);
    inner_names(name)
        .chain(without_last)
        .any(|part| part.len() > 3 && strings.contains(&key(part)))
}

/// Where each word of `name` after the first begins.
fn word_starts(name: &str) -> impl DoubleEndedIterator<Item = usize> {
    name.char_indices()
        .filter(|(at, c)| *at > 0 && c.is_uppercase())
        .map(|(at, _)| at)
}

/// `name` without its first word, and without its last as well: `OnSale` in `scopeOnSale`,
/// `PaymentLabel` in `getPaymentLabelAttribute`.
fn inner_names(name: &str) -> impl Iterator<Item = &str> {
    let second = word_starts(name).next();
    let last = word_starts(name).next_back();
    let rest = second.map(|second| &name[second..]);
    let middle = second
        .zip(last)
        .filter(|(second, last)| second < last)
        .map(|(second, last)| &name[second..last]);
    rest.into_iter().chain(middle)
}

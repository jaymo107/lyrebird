//! What installed dependencies declare, read when `unused` runs, so that nothing about a framework
//! is written down here.

use super::unused::LOOKS_FOR;
use crate::language::Declarations;
use std::collections::{HashMap, HashSet};

/// What the rest of `name` is, if `start` is a word it begins with: `Saved` in `onSaved`.
pub fn stem<'a>(name: &'a str, start: &str) -> Option<&'a str> {
    name.strip_prefix(start)
        .filter(|rest| start.ends_with('_') || rest.starts_with(char::is_uppercase))
}

/// `stem`, but a name in one case has no words to break at, so a long enough rest will do.
fn stem_or_rest<'a>(name: &'a str, start: &str) -> Option<&'a str> {
    let one_case = !name.chars().any(char::is_uppercase);
    stem(name, start).or_else(|| {
        name.strip_prefix(start)
            .filter(|rest| one_case && rest.len() >= SHORTEST)
    })
}

/// What PHP itself calls on the interfaces and classes an application builds on, and `None` for
/// names that are not PHP's.
fn builtin(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "ArrayAccess" => Some(&["offsetExists", "offsetGet", "offsetSet", "offsetUnset"]),
        "Countable" => Some(&["count"]),
        "Iterator" => Some(&["current", "key", "next", "rewind", "valid"]),
        "IteratorAggregate" => Some(&["getIterator"]),
        "JsonSerializable" => Some(&["jsonSerialize"]),
        "Serializable" => Some(&["serialize", "unserialize"]),
        "Stringable" | "stdClass" | "Throwable" => Some(&[]),
        _ if !name.contains('\\') && (name.ends_with("Exception") || name.ends_with("Error")) => {
            Some(&[])
        }
        _ => None,
    }
}

/// Shorter starts and endings, such as `get`, would match nearly anything.
const SHORTEST: usize = 4;

/// What a type builds on, the methods a subclass could override, and the package it is from.
type Declared = (Vec<String>, HashSet<String>, String);

/// How a package builds the names of what it calls.
#[derive(Default)]
struct Built {
    starts: HashSet<String>,
    endings: HashSet<String>,
    pairs: HashSet<(String, String)>,
    /// Methods it asks for by name.
    called: HashSet<String>,
}

impl Built {
    /// The stems that these pieces take off `name`, a class's or a method's.
    fn stems<'a>(&'a self, name: &'a str, class: bool) -> impl Iterator<Item = &'a str> {
        let lone: Box<dyn Iterator<Item = &str>> = if class {
            Box::new(
                self.endings
                    .iter()
                    .filter(|ending| ending.len() >= SHORTEST)
                    .filter_map(|ending| name.strip_suffix(ending.as_str())),
            )
        } else {
            Box::new(
                self.starts
                    .iter()
                    .filter(|start| start.len() >= SHORTEST)
                    .filter_map(|start| stem_or_rest(name, start)),
            )
        };
        // PHP ignores capitals in method names, so Eloquent finds `getAvatarattribute` too.
        let pairs = self.pairs.iter().filter_map(|(start, end)| {
            let middle = stem_or_rest(name, start)?;
            let at = middle.len().checked_sub(end.len())?;
            (middle.is_char_boundary(at) && middle[at..].eq_ignore_ascii_case(end) && at > 0)
                .then(|| &middle[..at])
        });
        lone.chain(pairs)
    }
}

/// Each type by its full name, and what each package builds.
#[derive(Default)]
pub struct Vendor {
    types: HashMap<String, Declared>,
    built: HashMap<String, Built>,
    /// Types something looks for the subclasses of.
    registered: HashSet<String>,
}

impl Vendor {
    pub fn add(&mut self, package: &str, declared: Declarations) {
        self.registered.extend(declared.registered);
        for class in declared
            .classes
            .into_iter()
            .filter(|class| !class.full_name.is_empty())
        {
            let (parents, methods, _) = self
                .types
                .entry(class.full_name)
                .or_insert_with(|| (Vec::new(), HashSet::new(), package.to_string()));
            parents.extend(class.qualified);
            methods.extend(class.methods);
        }
        let built = self.built.entry(package.to_string()).or_default();
        // A pair's first half is not also a start of its own.
        let halves: HashSet<&String> = declared.pairs.iter().map(|(start, _)| start).collect();
        built.starts.extend(
            declared
                .prefixes
                .iter()
                .filter(|start| !halves.contains(start))
                .cloned(),
        );
        built.endings.extend(declared.endings);
        built.pairs.extend(declared.pairs);
        built.called.extend(declared.called);
    }

    pub fn register(&mut self, names: impl IntoIterator<Item = String>) {
        self.registered.extend(names);
    }

    /// Names a type's parents in full, for those written without their namespace in the same one.
    pub fn resolve(&mut self) {
        let declared: HashSet<String> = self.types.keys().cloned().collect();
        for (name, (parents, _, _)) in &mut self.types {
            let Some((namespace, _)) = name.rsplit_once('\\') else {
                continue;
            };
            for parent in parents.iter_mut().filter(|parent| !parent.contains('\\')) {
                let same = format!("{namespace}\\{parent}");
                if declared.contains(&same) {
                    *parent = same;
                }
            }
        }
    }

    /// The stems that any package could take off `name` to leave something that is written.
    pub fn stems<'a>(&'a self, name: &'a str, class: bool) -> impl Iterator<Item = &'a str> {
        self.built
            .values()
            .flat_map(move |built| built.stems(name, class))
    }

    /// Whether this type and everything it builds on is installed, or is one of PHP's own.
    pub fn knows(&self, name: &str) -> bool {
        let start = name;
        let mut seen = HashSet::new();
        let mut next = vec![name];
        while let Some(name) = next.pop() {
            if !seen.insert(name) || builtin(name).is_some() {
                continue;
            }
            let Some((parents, _, _)) = self.types.get(name) else {
                // Below an installed type, a bare name nothing installed answers to is PHP's own.
                if name.contains('\\') || name == start {
                    return false;
                }
                continue;
            };
            next.extend(parents.iter().map(String::as_str));
        }
        true
    }

    /// Whether PHP or one of these types, or something they build on, declares `method`.
    pub fn calls<'a>(&'a self, types: impl IntoIterator<Item = &'a str>, method: &str) -> bool {
        self.chain(types).iter().any(|(name, declared)| {
            builtin(name).is_some_and(|methods| methods.contains(&method))
                || declared.is_some_and(|(_, methods, _)| methods.contains(method))
        })
    }

    /// Whether a package that declares one of these types or what they build on asks for `name` by
    /// name.
    pub fn asks_for<'a>(&'a self, types: impl IntoIterator<Item = &'a str>, name: &str) -> bool {
        self.packages(types)
            .any(|built| built.called.contains(name))
    }

    /// Whether such a package builds `name` out of a stem that `written` says is written somewhere.
    pub fn builds<'a>(
        &'a self,
        types: impl IntoIterator<Item = &'a str>,
        name: &str,
        class: bool,
        written: impl Fn(&str) -> bool,
    ) -> bool {
        self.packages(types)
            .any(|built| built.stems(name, class).any(&written))
    }

    /// What the packages that declare one of these types, or something they build on, build.
    fn packages<'a>(
        &'a self,
        types: impl IntoIterator<Item = &'a str>,
    ) -> impl Iterator<Item = &'a Built> {
        let packages: HashSet<&String> = self
            .chain(types)
            .into_iter()
            .filter_map(|(_, declared)| declared.map(|(_, _, package)| package))
            .collect();
        packages
            .into_iter()
            .filter_map(|package| self.built.get(package))
    }

    /// Whether something looks for the subclasses of one of these types or of what they build on. A
    /// type counts only if it is installed or `in_app`: PHP's own `Throwable` would match anything.
    pub fn registers<'a>(
        &'a self,
        types: impl IntoIterator<Item = &'a str>,
        in_app: impl Fn(&str) -> bool,
    ) -> bool {
        self.chain(types).iter().any(|(name, _)| {
            self.registered.contains(*name) && (self.types.contains_key(*name) || in_app(name))
        })
    }

    /// These types and everything they build on, with what is installed of each.
    fn chain<'a>(
        &'a self,
        types: impl IntoIterator<Item = &'a str>,
    ) -> Vec<(&'a str, Option<&'a Declared>)> {
        let mut seen = HashSet::new();
        let mut next: Vec<&str> = types.into_iter().collect();
        let mut found = Vec::new();
        while let Some(name) = next.pop() {
            if seen.insert(name) {
                let declared = self.types.get(name);
                found.push((name, declared));
                next.extend(
                    declared
                        .into_iter()
                        .flat_map(|declared| declared.0.iter())
                        .map(String::as_str),
                );
            }
        }
        found
    }
}

/// What a dependency file could matter for, read without parsing it.
#[derive(Default)]
pub struct Outline {
    /// The names after `class`, `trait`, `interface` and `enum`, even in comments and strings.
    pub types: Vec<String>,
    /// It may say that something looks for the subclasses of a type.
    pub looks: bool,
}

pub fn outline(source: &[u8]) -> Outline {
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80;
    let mut outline = Outline::default();
    let mut at = 0;
    while at < source.len() {
        if !word(source[at]) {
            at += 1;
            continue;
        }
        let end = at + source[at..].iter().take_while(|&&byte| word(byte)).count();
        let found = &source[at..end];
        outline.looks |= LOOKS_FOR.iter().any(|name| name.as_bytes() == found);
        if ["class", "trait", "interface", "enum"]
            .iter()
            .any(|keyword| found.eq_ignore_ascii_case(keyword.as_bytes()))
        {
            let name = after_comments(&source[end..]);
            let length = name.iter().take_while(|&&byte| word(byte)).count();
            if length > 0 {
                let name = String::from_utf8_lossy(&name[..length]);
                outline.types.push(name.into_owned());
            }
        }
        at = end;
    }
    outline
}

/// `source` without the spaces and comments it starts with.
fn after_comments(mut source: &[u8]) -> &[u8] {
    loop {
        source = source.trim_ascii_start();
        let past = |end: &[u8]| {
            source
                .windows(end.len())
                .position(|found| found == end)
                .map_or(source.len(), |at| at + end.len())
        };
        if source.starts_with(b"/*") {
            source = &source[past(b"*/")..];
        } else if source.starts_with(b"//") || source.starts_with(b"#") {
            source = &source[past(b"\n")..];
        } else {
            return source;
        }
    }
}

/// Where Composer installed the dependencies: `config.vendor-dir`, else `vendor`.
pub fn folder(top: &std::path::Path) -> std::path::PathBuf {
    std::fs::read(top.join("composer.json"))
        .ok()
        .and_then(|json| serde_json::from_slice::<serde_json::Value>(&json).ok())
        .and_then(|json| json["config"]["vendor-dir"].as_str().map(str::to_owned))
        .map_or_else(|| top.join("vendor"), |dir| top.join(dir))
}

/// Whether a `composer.json` in this folder or its parent names this folder as `config.vendor-dir`.
pub fn is_vendor_dir(dir: &std::path::Path) -> bool {
    [Some(dir), dir.parent()]
        .into_iter()
        .flatten()
        .any(|owner| {
            owner.join("composer.json").is_file() && folder(owner).components().eq(dir.components())
        })
}

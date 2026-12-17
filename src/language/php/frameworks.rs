//! The methods Laravel, Livewire and Filament call, so that `unused` leaves them alone without
//! reading any dependency. `spike/framework_hooks.php` writes the table.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// Each type's parents and methods, where `handle*` is every name it builds that starts so. `*` is
/// not a type: it holds the names they call on objects without declaring them.
static TYPES: LazyLock<HashMap<&str, (&str, &str)>> = LazyLock::new(|| {
    include_str!("frameworks.tsv")
        .lines()
        .filter_map(|line| {
            let (name, rest) = line.split_once('\t')?;
            Some((name, rest.split_once('\t')?))
        })
        .collect()
});

/// Whether this is a type from one of the frameworks, written with its namespace.
pub fn knows(name: &str) -> bool {
    TYPES.contains_key(name)
}

/// Whether something that extends, implements or uses these types may be called by `method`.
pub fn calls<'a>(types: impl IntoIterator<Item = &'a str>, method: &str) -> bool {
    let mut next: Vec<&str> = types.into_iter().filter(|name| knows(name)).collect();
    if next.is_empty() {
        return false;
    }
    next.push("*");
    let mut seen = HashSet::new();
    while let Some(name) = next.pop() {
        let Some(&(parents, methods)) = TYPES.get(name) else {
            continue;
        };
        if !seen.insert(name) {
            continue;
        }
        if methods.split(' ').any(|declared| names(declared, method)) {
            return true;
        }
        next.extend(parents.split(' '));
    }
    false
}

fn names(declared: &str, method: &str) -> bool {
    match declared.strip_suffix('*') {
        Some(start) => method
            .strip_prefix(start)
            .is_some_and(|rest| rest.starts_with(char::is_uppercase)),
        None => declared == method,
    }
}

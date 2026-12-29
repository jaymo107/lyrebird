use crate::component::Files;
use crate::matching::{Group, Kind, Member, Tier, saved_lines, saved_with_deletions};
use crate::unit;
use crate::unused::{Found, SameValue, Unused};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::io::ErrorKind;
use std::path::Path;

pub const MEMBER_CAP: usize = 8;
pub const DISMISSED: &str = ".lyrebird-dismissed";
const NOTE_RESERVE: usize = 240;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const DIFFERENCES_SHOWN: usize = 3;
const VALUES_SHOWN: usize = 4;
const VALUE_WIDTH: usize = 24;

#[derive(Serialize, Deserialize)]
pub struct Report {
    #[serde(default)]
    pub version: String,
    pub root: String,
    pub level: Tier,
    pub files: usize,
    pub functions: usize,
    pub groups: Vec<Group>,
}

// Smaller unlisted copies bring back hundreds of tiny repeats (measured on public projects).
const NEW_COPY_LINES: usize = 20;

pub fn rank(groups: &mut [Group]) {
    groups.sort_by(|a, b| {
        let weaker = |g: &Group| g.tier == Tier::Related;
        let size = |g: &Group| (g.removable, g.members.len(), g.lines);
        weaker(a).cmp(&weaker(b)).then_with(|| match weaker(a) {
            true => b.evidence.total_cmp(&a.evidence),
            false => size(b).cmp(&size(a)),
        })
    });
}

/// The order of the report. Identical small repeats go after the other exact groups, but only once
/// repeats are dropped: ranked last earlier, they would lose their lines to groups saving less.
pub fn rank_listed(groups: &mut [Group]) {
    rank(groups);
    groups.sort_by_key(|g| {
        (
            g.tier == Tier::Related,
            g.apart.is_none() && g.small_repeat(),
        )
    });
}

/// What each group is worth when a line already counted for an earlier group counts again for nobody.
pub fn credited(groups: &[Group]) -> Vec<f64> {
    let mut claimed: HashSet<(&str, usize)> = HashSet::new();
    groups
        .iter()
        .map(|group| {
            if group.dismissed || group.removable == 0 || group.apart.is_some() {
                return 0.0;
            }
            let lines: HashSet<(&str, usize)> = group
                .members
                .iter()
                .flat_map(|m| (m.start..=m.end).map(|line| (m.path.as_str(), line)))
                .collect();
            let unclaimed = lines.iter().filter(|line| !claimed.contains(*line)).count();
            claimed.extend(lines.iter());
            group.removable as f64 * unclaimed as f64 / lines.len() as f64
        })
        .collect()
}

fn lines_saved(credits: impl Iterator<Item = f64>) -> usize {
    credits.sum::<f64>().round() as usize
}

pub fn mark_unused(groups: &mut [Group], items: &[Unused]) {
    let mut by_path: HashMap<&str, Vec<&Unused>> = HashMap::new();
    for item in items.iter().filter(|item| !item.outside) {
        by_path.entry(&item.path).or_default().push(item);
    }
    for member in groups.iter_mut().flat_map(|group| &mut group.members) {
        member.unused = by_path.get(member.path.as_str()).is_some_and(|inside| {
            inside
                .iter()
                .any(|item| item.start <= member.start && member.end <= item.end)
        });
    }
    groups
        .iter_mut()
        .filter(|group| group.apart.is_none())
        .for_each(price_deletions);
}

/// Prices the unused copies as deleted and only the rest as merged.
fn price_deletions(group: &mut Group) {
    let (unused, kept): (Vec<&Member>, Vec<&Member>) =
        group.members.iter().partition(|member| member.unused);
    if unused.is_empty() {
        return;
    }
    let deleted = covered(unused)
        .iter()
        .map(|(_, first, last)| last - first + 1)
        .sum();
    let lengths: Vec<usize> = kept.iter().map(|m| m.end - m.start + 1).collect();
    // The kept copies cannot save more than the whole group did, shared runs and traits included.
    let kept_merge = saved_lines(&lengths, group.similarity, 0).min(group.removable);
    group.removable = saved_with_deletions(deleted, kept.len(), kept_merge);
}

/// What the groups above have done with one line of a file.
#[derive(Clone, Default)]
struct Line {
    listed_in: Vec<usize>,
    rescued: bool,
    revealed: bool,
}

/// The lines these members cover, each once, as `(path, first, last)`.
fn covered<'a>(members: impl IntoIterator<Item = &'a Member>) -> Vec<(&'a str, usize, usize)> {
    let mut ranges: Vec<_> = members
        .into_iter()
        .map(|member| (member.path.as_str(), member.start, member.end))
        .collect();
    ranges.sort_unstable();
    ranges.dedup_by(|next, kept| {
        let overlaps = next.0 == kept.0 && next.1 <= kept.2;
        if overlaps {
            kept.2 = kept.2.max(next.2);
        }
        overlaps
    });
    ranges
}

fn each_line(
    files: &mut HashMap<String, Vec<Line>>,
    ranges: &[(&str, usize, usize)],
    mut change: impl FnMut(&mut Line),
) {
    for &(path, first, last) in ranges {
        if let Some(file) = files.get_mut(path) {
            file[first..=last].iter_mut().for_each(&mut change);
        }
    }
}

/// Drops groups whose lines are mostly listed already. Each is priced as it is reached, so the
/// order they were ranked in still decides which of two repeats stays.
pub fn drop_repeated(groups: &mut Vec<Group>, mut price: impl FnMut(&mut Group)) {
    // Indexed by line number: hashing every line of every member took minutes on large files.
    let mut files: HashMap<String, Vec<Line>> = HashMap::new();
    let mut priced_away: HashSet<usize> = HashSet::new();
    let mut apart: HashSet<usize> = HashSet::new();
    let mut kept = 0;
    groups.retain_mut(|group| {
        let saved = group.removable;
        price(group);
        let mut new_lines = 0;
        for member in &group.members {
            let file = files.entry(member.path.clone()).or_default();
            if file.len() <= member.end {
                file.resize_with(member.end + 1, Line::default);
            }
            let own = &file[member.start..=member.end];
            let listed = own
                .iter()
                .filter(|line| !line.listed_in.is_empty() || line.rescued)
                .count();
            if listed * 2 <= own.len() {
                new_lines = new_lines.max(own.len() - listed);
            }
        }
        let ranges = covered(&group.members);
        let (mut lines, mut already_revealed) = (0, 0);
        let mut shared: HashMap<usize, usize> = HashMap::new();
        for &(path, first, last) in &ranges {
            for line in &files[path][first..=last] {
                lines += 1;
                already_revealed += usize::from(line.revealed);
                for earlier in &line.listed_in {
                    *shared.entry(*earlier).or_default() += 1;
                }
            }
        }
        let mut hiders = shared
            .iter()
            .filter(|(_, count)| *count * 2 > lines)
            .map(|(earlier, _)| earlier)
            .peekable();
        if hiders.peek().is_some() {
            // A rescued group claims no lines for later groups, so it never hides one.
            if new_lines >= NEW_COPY_LINES {
                each_line(&mut files, &ranges, |line| line.rescued = true);
                return true;
            }
            // A group priced away is not listed, so what only it hid is. That claims no lines
            // for the groups below either, which then stay as they were. A group kept apart is
            // not listed by default either, but it hides what is kept apart with it.
            let listable = group.apart.is_none();
            let unlisted = |earlier: &usize| {
                priced_away.contains(earlier) || listable && apart.contains(earlier)
            };
            let uncovered =
                group.saves_lines() && hiders.all(unlisted) && already_revealed * 2 <= lines;
            if uncovered && listable {
                each_line(&mut files, &ranges, |line| line.revealed = true);
            }
            return uncovered;
        }
        if saved > 0 && !group.saves_lines() {
            priced_away.insert(kept);
        }
        if group.apart.is_some() {
            apart.insert(kept);
        }
        each_line(&mut files, &ranges, |line| line.listed_in.push(kept));
        kept += 1;
        true
    });
}

/// Names a group by the code of its copies, so that moving them or renaming their files keeps it.
pub fn identify(group: &mut Group, sources: &mut Files) {
    let markup = group.kind.is_markup();
    // A component's members mix template and script, so it is named by the groups it came from.
    let mut hashes: Vec<u64> = match group.kind {
        Kind::Components => group
            .parts
            .iter_mut()
            .map(|part| {
                identify(part, sources);
                u64::from_str_radix(&part.id, 16).expect("identify writes hex")
            })
            .collect(),
        _ => group
            .members
            .iter()
            .map(|member| sources.fingerprint(member, markup))
            .collect(),
    };
    hashes.sort_unstable();
    let hash = unit::fold(unit::SEED, hashes);
    group.id = format!("{:08x}", (hash ^ (hash >> 32)) as u32);
}

fn dismissal_file(path: &Path) -> Result<String, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(format!("cannot read {}: {error}", path.display())),
    }
}

fn first_words(text: &str) -> HashSet<&str> {
    text.lines()
        .filter_map(|line| line.split_whitespace().next())
        .collect()
}

/// The ids left alone under `root`. The rest of each line is a note.
pub fn dismissed(root: &Path) -> HashSet<String> {
    let text = dismissal_file(&root.join(DISMISSED)).unwrap_or_else(|error| {
        eprintln!("warning: {error}");
        String::new()
    });
    first_words(&text).into_iter().map(str::to_string).collect()
}

pub fn dismiss(root: &Path, ids: &[String]) -> Result<(), String> {
    let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    if let Some(bad) = ids.iter().find(|id| id.len() != 8 || !id.bytes().all(hex)) {
        return Err(format!("{bad} is not a group id, as `scan` prints it"));
    }
    let path = root.join(DISMISSED);
    let text = dismissal_file(&path)?;
    let mut known = first_words(&text);
    let mut added: String = ids
        .iter()
        .filter(|id| known.insert(id))
        .map(|id| format!("{id}\n"))
        .collect();
    if !text.is_empty() && !text.ends_with('\n') {
        added.insert(0, '\n');
    }
    std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&path)
        .and_then(|mut file| std::io::Write::write_all(&mut file, added.as_bytes()))
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

pub fn describe(group: &mut Group, sources: &mut Files) {
    identify(group, sources);
    if group.kind == Kind::Components {
        for part in &mut group.parts {
            describe(part, sources);
        }
        let half = |name, is_markup| {
            let mut parts = group
                .parts
                .iter()
                .filter(|p| p.kind.is_markup() == is_markup);
            let largest = parts.clone().next().map_or("", |part| &part.differs);
            let changed = parts.find(|part| part.differs != "identical");
            format!("{name} {}", changed.map_or(largest, |part| &part.differs))
        };
        group.differs = format!("{}, {}", half("template", true), half("script", false));
        return;
    }
    // Its members can be different methods, which would otherwise be compared word by word.
    if group.trait_classes.is_some() {
        group.differs = "identical".to_string();
        return;
    }
    if group.similarity == 1.0 {
        group.differs = listed(sources.differing(&group.members, group.kind.is_markup()));
    } else if group.differs.is_empty() {
        group.differs = "structure differs".to_string();
    }
}

fn listed(sets: Vec<Vec<String>>) -> String {
    let mut shown: Vec<String> = Vec::new();
    for mut values in sets {
        if shown.len() == DIFFERENCES_SHOWN {
            break;
        }
        values.sort_unstable();
        values.dedup();
        if values.len() > 1 {
            let clipped: Vec<String> = values
                .iter()
                .take(VALUES_SHOWN)
                .map(|v| v.chars().take(VALUE_WIDTH).collect())
                .collect();
            let entry = clipped.join("|");
            if !shown.contains(&entry) {
                shown.push(entry);
            }
        }
    }
    match shown.is_empty() {
        true => "identical".to_string(),
        false => format!("differs: {}", shown.join("; ")),
    }
}

fn block(number: usize, group: &Group, cap: usize) -> String {
    let weaker = if group.tier == Tier::Related {
        "related "
    } else {
        ""
    };
    let advice = group.trait_classes.map_or_else(String::new, |classes| {
        format!(", move into a trait used by {classes} classes")
    });
    let apart = group
        .apart
        .map_or_else(String::new, |reason| format!(" ({})", reason.name()));
    let mut out = format!(
        "[{number} {}] {weaker}{} x{}, {} lines each, ~{} removable, sim {:.2}, {}{advice}{apart}\n",
        group.id,
        group.kind.name(),
        match group.kind {
            Kind::Components => group.files().len(),
            _ => group.trait_classes.unwrap_or(group.members.len()),
        },
        group.lines,
        group.removable,
        group.similarity,
        group.differs,
    );
    let unused = group.members.iter().filter(|member| member.unused).count();
    if unused == group.members.len() {
        out.push_str("  nothing in this repo refers to any copy: delete, don't merge\n");
    } else if unused > 0 {
        writeln!(
            out,
            "  nothing in this repo refers to {unused} of {}: delete those, don't merge",
            group.members.len()
        )
        .expect("writing to a String");
    }
    // A trait can hold several methods of one class, which share a line.
    match group.kind {
        Kind::Components => component_lines(&mut out, &group.members, cap),
        _ if group.trait_classes.is_some() => component_lines(&mut out, &group.members, cap),
        _ => member_lines(&mut out, &group.members.iter().collect::<Vec<_>>(), cap),
    }
    out
}

fn component_lines(out: &mut String, members: &[Member], cap: usize) {
    let files: Vec<&[Member]> = members.chunk_by(|a, b| a.path == b.path).collect();
    for file in files.iter().take(cap) {
        let spans: Vec<String> = file
            .iter()
            .map(|m| {
                let name = if m.name.is_empty() {
                    "<script>"
                } else {
                    &m.name
                };
                format!("{}-{} {name}{}", m.start, m.end, unused_mark(m))
            })
            .collect();
        writeln!(out, "  {}:{}", file[0].path, spans.join(", ")).expect("writing to a String");
    }
    if files.len() > cap {
        writeln!(out, "  +{} more", files.len() - cap).expect("writing to a String");
    }
}

fn unused_mark(member: &Member) -> &'static str {
    match member.unused {
        true => " (unused)",
        false => "",
    }
}

pub fn member_lines(out: &mut String, members: &[&Member], cap: usize) {
    for member in members.iter().take(cap) {
        let line = format!(
            "  {}:{}-{} {}{}",
            member.path,
            member.start,
            member.end,
            member.name,
            unused_mark(member)
        );
        writeln!(out, "{}", line.trim_end()).expect("writing to a String");
    }
    if members.len() > cap {
        writeln!(out, "  +{} more", members.len() - cap).expect("writing to a String");
    }
}

pub fn text(
    report: &mut Report,
    sources: &mut Files,
    budget: Option<usize>,
    more: Option<(Tier, usize)>,
    from: usize,
) -> Result<String, String> {
    let credits = credited(&report.groups);
    let removable = lines_saved(credits.iter().copied());
    let mut out = format!(
        "# lyrebird {VERSION} scan {}: {} functions, {} groups, ~{removable} removable lines\n",
        report.root,
        report.functions,
        report
            .groups
            .iter()
            .filter(|group| !group.dismissed)
            .count()
    );
    let hidden = report.groups.iter().filter(|group| group.dismissed).count();
    let hidden_note = match hidden {
        0 => String::new(),
        1 => format!("# 1 dismissed group hidden ({DISMISSED})\n"),
        _ => format!("# {hidden} dismissed groups hidden ({DISMISSED})\n"),
    };
    let mut left: Vec<f64> = Vec::new();
    let mut saving_nothing = 0;
    let mut kept_apart = 0;
    // A dismissed group keeps its number, so that dismissing one does not move the next page.
    let mut number = 0;
    let mut listed = 0;
    let mut next = from;
    for (group, credit) in report.groups.iter_mut().zip(credits) {
        if budget.is_some() && group.apart.is_some() {
            kept_apart += usize::from(!group.dismissed);
            continue;
        }
        if budget.is_some() && !group.worth_listing() {
            saving_nothing += usize::from(!group.dismissed);
            continue;
        }
        number += 1;
        if group.dismissed || number < from {
            continue;
        }
        if !left.is_empty() {
            left.push(credit);
            continue;
        }
        describe(group, sources);
        let mut entry = block(
            number,
            group,
            if budget.is_some() {
                MEMBER_CAP
            } else {
                usize::MAX
            },
        );
        if group.tier == Tier::Related && !out.contains("# related") {
            entry = format!("# related: weaker matches, ordered by shared evidence\n{entry}");
        }
        let reserve = NOTE_RESERVE + hidden_note.len();
        if budget.is_some_and(|limit| out.len() + entry.len() + reserve > limit) {
            next = number;
            left.push(credit);
            continue;
        }
        out.push_str(&entry);
        listed += 1;
    }
    if from > 1 && from > number {
        return Err(format!("--from {from} is past the last group ({number})"));
    }
    if !left.is_empty() {
        let lines = lines_saved(left.iter().copied());
        // A page too small for one group would only point at itself.
        let onwards = match listed {
            0 => "use --all or a larger --budget".to_string(),
            _ => format!("next: --from {next}, or --all"),
        };
        writeln!(
            out,
            "# omitted {} groups (~{lines} removable lines); {onwards}",
            left.len()
        )
        .expect("writing to a String");
    }
    if saving_nothing > 0 {
        let groups = match saving_nothing {
            1 => "group saves",
            _ => "groups save",
        };
        writeln!(out, "{saving_nothing} more {groups} no lines; see --all")
            .expect("writing to a String");
    }
    if kept_apart > 0 {
        let groups = match kept_apart {
            1 => "group",
            _ => "groups",
        };
        writeln!(
            out,
            "{kept_apart} {groups} of generated code, migrations or declarations kept apart; see --all"
        )
        .expect("writing to a String");
    }
    out.push_str(&hidden_note);
    if let Some((next, count)) = more.filter(|m| m.1 > 0) {
        writeln!(out, "{count} more groups with --level {}", next.name())
            .expect("writing to a String");
    }
    Ok(out)
}

/// What the header calls the items. Only a class or a component has a space in its name:
/// `trait Scans`, `component Card`.
fn unused_kinds(items: &[Unused]) -> &'static str {
    let component = |item: &&Unused| item.name.starts_with("component ");
    let components = items.iter().filter(component).count();
    if components > 0 && components == items.len() {
        return "components";
    }
    let class = items
        .iter()
        .any(|item| item.name.contains(' ') && !component(&item));
    match (components > 0, class) {
        (true, true) => "components, classes and functions",
        (true, false) => "components and functions",
        (false, true) => "classes and functions",
        (false, false) => "functions",
    }
}

pub fn unused_text(root: &str, found: &Found, budget: Option<usize>) -> String {
    let size = |start: usize, end: usize| end - start + 1;
    let lines: usize = found.items.iter().map(|i| size(i.start, i.end)).sum();
    let kinds = unused_kinds(&found.items);
    let mut out = format!(
        "# lyrebird {VERSION} unused {root}: {} {kinds}, ~{lines} lines that nothing in this repo refers to. Callers outside it are not checked.\n",
        found.items.len()
    );
    if found.library {
        out.push_str("# This is a library, so outside code may call any of these.\n");
    }
    let mut cut: Option<(usize, usize)> = None;
    for (shown, item) in found.items.iter().enumerate() {
        let outside = match item.outside {
            true => " (may be called from outside)",
            false => "",
        };
        let entry = format!(
            "{}:{}-{} {}{outside}\n",
            item.path, item.start, item.end, item.name
        );
        if over_budget(&out, &entry, budget) {
            let left = &found.items[shown..];
            cut = Some((left.len(), left.iter().map(|i| size(i.start, i.end)).sum()));
            break;
        }
        out.push_str(&entry);
    }
    let hidden = match cut {
        Some(_) => found.parameters.len(),
        None => push_parameters(&mut out, &found.parameters, budget),
    };
    let parameters = match hidden {
        0 => String::new(),
        1 => "1 parameter".to_string(),
        _ => format!("{hidden} parameters"),
    };
    match (cut, hidden) {
        (Some((count, lines)), 0) => writeln!(
            out,
            "# omitted {count} (~{lines} lines); use --all or a larger --budget"
        ),
        (Some((count, lines)), _) => writeln!(
            out,
            "# omitted {count} (~{lines} lines) and {parameters}; use --all or a larger --budget"
        ),
        (None, 0) => Ok(()),
        (None, _) => writeln!(
            out,
            "# omitted {parameters}; use --all or a larger --budget"
        ),
    }
    .expect("writing to a String");
    out
}

fn over_budget(out: &str, entry: &str, budget: Option<usize>) -> bool {
    budget.is_some_and(|limit| out.len() + entry.len() + NOTE_RESERVE > limit)
}

/// The parameters that fit, after a line saying what they are. How many were left out.
fn push_parameters(out: &mut String, parameters: &[SameValue], budget: Option<usize>) -> usize {
    if parameters.is_empty() {
        return 0;
    }
    let (count, verb) = match parameters.len() {
        1 => ("1 parameter".to_string(), "gets"),
        many => (format!("{many} parameters"), "get"),
    };
    let header = format!(
        "# {count} {verb} the same value from every call in this repo: use it inside and drop the parameter.\n"
    );
    if over_budget(out, &header, budget) {
        return parameters.len();
    }
    out.push_str(&header);
    for (shown, parameter) in parameters.iter().enumerate() {
        let filled = match &parameter.value {
            Some(value) => format!("always {value}"),
            None => "never passed".to_string(),
        };
        let entry = format!(
            "{}:{}-{} {} {} {filled} ({} calls)\n",
            parameter.path,
            parameter.start,
            parameter.end,
            parameter.name,
            parameter.parameter,
            parameter.calls
        );
        if over_budget(out, &entry, budget) {
            return parameters.len() - shown;
        }
        out.push_str(&entry);
    }
    0
}

pub fn unused_json(root: &str, found: &Found) -> String {
    serde_json::json!({
        "version": VERSION,
        "root": root,
        "library": found.library,
        "items": found.items,
        "parameters": found.parameters,
    })
    .to_string()
}

pub fn compare(before: &Report, after: &Report) -> Result<String, String> {
    if before.version != after.version {
        let name = |report: &Report| match report.version.is_empty() {
            true => "unknown".to_string(),
            false => report.version.clone(),
        };
        return Err(format!(
            "reports were made by different versions ({} and {}), which count lines differently",
            name(before),
            name(after)
        ));
    }
    if before.level != after.level {
        return Err(format!(
            "reports were made at different levels ({} and {})",
            before.level.name(),
            after.level.name()
        ));
    }
    let totals = |report: &Report| {
        [
            report.groups.len(),
            report.groups.iter().map(|group| group.members.len()).sum(),
            lines_saved(credited(&report.groups).into_iter()),
        ]
    };
    let (old, new) = (totals(before), totals(after));
    let rows = ["groups", "members", "removable lines"];
    let lines: Vec<String> = (0..3)
        .map(|row| {
            format!(
                "{} {} -> {} ({:+})",
                rows[row],
                old[row],
                new[row],
                new[row] as i64 - old[row] as i64
            )
        })
        .collect();
    Ok(lines.join("\n") + "\n")
}

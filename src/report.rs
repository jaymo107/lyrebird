use crate::component::Markup;
use crate::language::{self, Language};
use crate::matching::{Group, Kind, Member, Tier};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::path::Path;

pub const MEMBER_CAP: usize = 8;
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

pub fn drop_repeated(groups: &mut Vec<Group>) {
    let mut listed_in: HashMap<(String, usize), Vec<usize>> = HashMap::new();
    let mut kept = 0;
    groups.retain(|group| {
        let lines: HashSet<(String, usize)> = group
            .members
            .iter()
            .flat_map(|member| (member.start..=member.end).map(|line| (member.path.clone(), line)))
            .collect();
        let mut shared: HashMap<usize, usize> = HashMap::new();
        for earlier in lines
            .iter()
            .filter_map(|line| listed_in.get(line))
            .flatten()
        {
            *shared.entry(*earlier).or_default() += 1;
        }
        if shared.values().any(|count| count * 2 > lines.len()) {
            return false;
        }
        for line in lines {
            listed_in.entry(line).or_default().push(kept);
        }
        kept += 1;
        true
    });
}

pub fn describe(group: &mut Group, root: &Path, languages: &[Language], markup: &mut Markup) {
    if group.kind == Kind::Components {
        for part in &mut group.parts {
            describe(part, root, languages, markup);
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
    group.differs = if group.similarity < 1.0 {
        "structure differs".to_string()
    } else if group.kind.is_markup() {
        listed(markup.differing(&group.members))
    } else {
        listed(differences(group, root, languages))
    };
}

fn differences(group: &Group, root: &Path, languages: &[Language]) -> Vec<Vec<String>> {
    let leaves: Vec<Vec<String>> = group
        .members
        .iter()
        .map(|member| {
            let source = std::fs::read(root.join(&member.path)).unwrap_or_default();
            language::for_path(languages, Path::new(&member.path))
                .filter(|language| !language.markup)
                .flat_map(|language| crate::unit::leaves(language, &source, member.bytes))
                .map(|leaf| leaf.text)
                .collect()
        })
        .collect();
    let width = leaves.iter().map(Vec::len).min().unwrap_or(0);
    (0..width)
        .map(|position| {
            leaves
                .iter()
                .map(|member| member[position].clone())
                .collect()
        })
        .collect()
}

fn listed(sets: Vec<Vec<String>>) -> String {
    let mut shown: Vec<String> = Vec::new();
    for mut values in sets {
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
        false => format!(
            "differs: {}",
            shown
                .into_iter()
                .take(DIFFERENCES_SHOWN)
                .collect::<Vec<_>>()
                .join("; ")
        ),
    }
}

fn block(number: usize, group: &Group, cap: usize) -> String {
    let weaker = if group.tier == Tier::Related {
        "related "
    } else {
        ""
    };
    let mut out = format!(
        "[{number}] {weaker}{} x{}, {} lines each, ~{} removable, sim {:.2}, {}\n",
        group.kind.name(),
        match group.kind {
            Kind::Components => group.files().len(),
            _ => group.members.len(),
        },
        group.lines,
        group.removable,
        group.similarity,
        group.differs,
    );
    match group.kind {
        Kind::Components => component_lines(&mut out, &group.members, cap),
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
                format!("{}-{} {}", m.start, m.end, m.name)
                    .trim_end()
                    .to_string()
            })
            .collect();
        writeln!(out, "  {}:{}", file[0].path, spans.join(", ")).expect("writing to a String");
    }
    if files.len() > cap {
        writeln!(out, "  +{} more", files.len() - cap).expect("writing to a String");
    }
}

pub fn member_lines(out: &mut String, members: &[&Member], cap: usize) {
    for member in members.iter().take(cap) {
        let line = format!(
            "  {}:{}-{} {}",
            member.path, member.start, member.end, member.name
        );
        writeln!(out, "{}", line.trim_end()).expect("writing to a String");
    }
    if members.len() > cap {
        writeln!(out, "  +{} more", members.len() - cap).expect("writing to a String");
    }
}

pub fn text(
    report: &mut Report,
    root: &Path,
    languages: &[Language],
    markup: &mut Markup,
    budget: Option<usize>,
    more: Option<(Tier, usize)>,
) -> String {
    let removable: usize = report.groups.iter().map(|group| group.removable).sum();
    let mut out = format!(
        "# lyrebird {VERSION} scan {}: {} functions, {} groups, ~{removable} removable lines\n",
        report.root,
        report.functions,
        report.groups.len()
    );
    let mut left: Vec<usize> = Vec::new();
    let mut saving_nothing = 0;
    let mut listed = 0;
    for group in report.groups.iter_mut() {
        if budget.is_some() && !group.worth_listing() {
            saving_nothing += 1;
            continue;
        }
        if !left.is_empty() {
            left.push(group.removable);
            continue;
        }
        describe(group, root, languages, markup);
        let mut entry = block(
            listed + 1,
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
        if budget.is_some_and(|limit| out.len() + entry.len() + NOTE_RESERVE > limit) {
            left.push(group.removable);
            continue;
        }
        out.push_str(&entry);
        listed += 1;
    }
    if !left.is_empty() {
        let lines: usize = left.iter().sum();
        writeln!(
            out,
            "# omitted {} groups (~{lines} removable lines); use --all or a larger --budget",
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
    if let Some((next, count)) = more.filter(|m| m.1 > 0) {
        writeln!(out, "{count} more groups with --level {}", next.name())
            .expect("writing to a String");
    }
    out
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
            report.groups.iter().map(|group| group.removable).sum(),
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

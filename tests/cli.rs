use serde_json::Value;
use std::process::{Command, Output};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/php");

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lyrebird"))
        .args(args)
        .output()
        .unwrap()
}

fn text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn scan_json(extra: &[&str]) -> Value {
    let mut args = vec!["scan", FIXTURES, "--json"];
    args.extend_from_slice(extra);
    serde_json::from_str(&text(&run(&args))).unwrap()
}

fn members(group: &Value) -> Vec<&str> {
    group["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["path"].as_str().unwrap())
        .collect()
}

fn groups_listing<'a>(report: &'a Value, paths: &[&str]) -> Vec<&'a Value> {
    report["groups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|group| paths.iter().all(|path| members(group).contains(path)))
        .collect()
}

fn groups_with<'a>(report: &'a Value, kind: &str, paths: &[&str]) -> Vec<&'a Value> {
    groups_listing(report, paths)
        .into_iter()
        .filter(|group| group["kind"] == kind)
        .collect()
}

#[test]
fn copies_match_after_edits() {
    let report = scan_json(&[]);
    for pair in [
        ["pairs/Invoice.php", "pairs/RenamedValues.php"],
        ["pairs/Parcel.php", "pairs/RenamedSymbols.php"],
        ["pairs/Ledger.php", "pairs/ExtraLine.php"],
    ] {
        assert_eq!(groups_listing(&report, &pair).len(), 1, "{pair:?}");
    }
}

#[test]
fn copy_with_several_edits_is_still_reported() {
    let report = scan_json(&[]);
    let pair = ["pairs/Ledger.php", "pairs/Drifted.php"];
    assert_eq!(groups_with(&report, "functions", &pair).len(), 1);
}

#[test]
fn levels_are_cumulative() {
    let has = |level: &str, pair: [&str; 2]| {
        !groups_listing(&scan_json(&["--level", level]), &pair).is_empty()
    };
    let has_functions = |level: &str, pair: [&str; 2]| {
        !groups_with(&scan_json(&["--level", level]), "functions", &pair).is_empty()
    };
    let renamed = ["pairs/Invoice.php", "pairs/RenamedValues.php"];
    let added_line = ["pairs/Ledger.php", "pairs/ExtraLine.php"];
    assert!(has("exact", renamed) && !has_functions("exact", added_line));
    assert!(has_functions("similar", added_line));
    let report = scan_json(&["--level", "related"]);
    assert!(
        report["groups"]
            .as_array()
            .unwrap()
            .iter()
            .all(|group| group["tier"].is_string())
    );
    let exact = text(&run(&["scan", FIXTURES, "--level", "exact"]));
    assert!(
        exact.contains("more groups with --level similar"),
        "{exact}"
    );
}

#[test]
fn lookalikes_do_not_match() {
    let report = scan_json(&[]);
    let any_lookalike = report["groups"]
        .as_array()
        .unwrap()
        .iter()
        .any(|group| members(group).contains(&"lookalikes/Settings.php"));
    assert!(!any_lookalike);
}

#[test]
fn shared_passage_is_a_statement_run() {
    let report = scan_json(&[]);
    let paths = ["passage/Brew.php", "passage/Craft.php"];
    assert_eq!(groups_with(&report, "statements", &paths).len(), 1);
    assert!(groups_with(&report, "functions", &paths).is_empty());
}

#[test]
fn repeated_block_is_reported() {
    let report = scan_json(&[]);
    let paths = [
        "repeat/CancelOrder.php",
        "repeat/ShipOrder.php",
        "repeat/NoteOrder.php",
        "repeat/ArchiveOrder.php",
    ];
    assert!(!groups_with(&report, "statements", &paths).is_empty());
}

#[test]
fn check_finds_original_inside_bigger_function() {
    let output = run(&[
        "check",
        &format!("{FIXTURES}/pairs/Bigger.php"),
        "--root",
        FIXTURES,
    ]);
    let out = text(&output);
    assert!(out.contains("contained"), "{out}");
    assert!(out.contains("pairs/Invoice.php"), "{out}");
}

#[test]
fn fail_flag_sets_exit_code() {
    let bigger = format!("{FIXTURES}/pairs/Bigger.php");
    let lookalikes = format!("{FIXTURES}/lookalikes/Settings.php");
    assert_eq!(
        run(&["check", &bigger, "--root", FIXTURES, "--fail"])
            .status
            .code(),
        Some(1)
    );
    let clean = run(&["check", &lookalikes, "--root", FIXTURES, "--fail"]);
    assert_eq!(clean.status.code(), Some(0));
    assert!(text(&clean).contains("no matches"));
    assert_eq!(
        run(&["check", &bigger, "--root", FIXTURES]).status.code(),
        Some(0)
    );
}

#[test]
fn budget_is_never_exceeded_and_omissions_are_counted() {
    let output = text(&run(&["scan", FIXTURES, "--budget", "700"]));
    assert!(output.len() <= 700, "{}", output.len());
    assert!(output.contains("omitted"), "{output}");
    let everything = text(&run(&["scan", FIXTURES, "--all"]));
    assert!(everything.len() > 700);
    assert!(!everything.contains("omitted"));
}

#[test]
fn only_limits_groups_but_compares_against_everything() {
    let all = scan_json(&[]);
    let only = scan_json(&["--only", "pairs/RenamedValues.php"]);
    let kept = only["groups"].as_array().unwrap();
    assert!(!kept.is_empty() && kept.len() < all["groups"].as_array().unwrap().len());
    assert!(
        kept.iter()
            .all(|group| members(group).contains(&"pairs/RenamedValues.php"))
    );
    assert!(
        kept.iter()
            .any(|group| members(group).contains(&"pairs/Invoice.php"))
    );
}

#[test]
fn compare_shows_totals_before_and_after() {
    let dir = std::env::temp_dir().join(format!("lyrebird-compare-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let before = dir.join("before.json");
    let after = dir.join("after.json");
    let scan = |root: String, path: &std::path::Path| {
        std::fs::write(path, run(&["scan", &root, "--json"]).stdout).unwrap();
    };
    scan(FIXTURES.to_string(), &before);
    scan(format!("{FIXTURES}/corpus"), &after);
    let before_groups = scan_json(&[])["groups"].as_array().unwrap().len();
    let out = text(&run(&[
        "compare",
        before.to_str().unwrap(),
        after.to_str().unwrap(),
    ]));
    assert!(
        out.contains(&format!("groups {before_groups} -> 0")),
        "{out}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn functions_with_empty_bodies_are_not_compared() {
    let report = scan_json(&["--level", "related"]);
    let any_empty = report["groups"]
        .as_array()
        .unwrap()
        .iter()
        .any(|group| members(group).iter().any(|path| path.starts_with("empty/")));
    assert!(!any_empty);
}

#[test]
fn groups_do_not_mostly_repeat_one_earlier_group() {
    for level in ["exact", "similar", "related"] {
        let report = scan_json(&["--level", level]);
        let mut earlier: Vec<std::collections::HashSet<(String, u64)>> = Vec::new();
        for group in report["groups"].as_array().unwrap() {
            let lines: std::collections::HashSet<(String, u64)> = group["members"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|member| {
                    let path = member["path"].as_str().unwrap().to_string();
                    (member["start"].as_u64().unwrap()..=member["end"].as_u64().unwrap())
                        .map(move |line| (path.clone(), line))
                })
                .collect();
            for before in &earlier {
                assert!(
                    lines.intersection(before).count() * 2 <= lines.len(),
                    "{level}: {group}"
                );
            }
            earlier.push(lines);
        }
    }
}

#[test]
fn header_counts_only_listed_groups() {
    let report = scan_json(&[]);
    let removable: u64 = report["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["removable"].as_u64().unwrap())
        .sum();
    let header = text(&run(&["scan", FIXTURES, "--all"]));
    assert!(
        header
            .lines()
            .next()
            .unwrap()
            .contains(&format!("~{removable} removable lines")),
        "{header}"
    );
}

#[test]
fn closed_pipe_exits_quietly() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lyrebird"))
        .args(["scan", FIXTURES, "--all"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success());
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("lyrebird-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const OPERATORS: [&str; 11] = ["+", "-", "*", "/", "%", ".", "&", "|", "^", "<<", ">>"];

fn repeated(operator: &str, times: usize) -> String {
    format!("        $total = $price {operator} $quantity;\n").repeat(times)
}

fn function_file(class: &str, body: &str) -> String {
    format!(
        "<?php\n\nclass {class}\n{{\n    public function run($price, $quantity)\n    {{\n{body}\n        return $total;\n    }}\n}}\n"
    )
}

fn write(dir: &std::path::Path, name: &str, contents: &str) {
    std::fs::write(dir.join(name), contents).unwrap();
}

fn run_in(args: &[&str], dir: &std::path::Path) -> Output {
    let mut all = vec![args[0], dir.to_str().unwrap()];
    all.extend_from_slice(&args[1..]);
    run(&all)
}

#[test]
fn related_output_is_identical_between_runs() {
    let dir = temp_dir("determinism");
    let hub: String = OPERATORS[..6]
        .iter()
        .map(|operator| repeated(operator, 8))
        .collect();
    write(&dir, "Hub.php", &function_file("Hub", &hub));
    for (index, operator) in OPERATORS[..6].iter().enumerate() {
        write(
            &dir,
            &format!("Leaf{index}.php"),
            &function_file(
                &format!("Leaf{index}"),
                &format!("{}{}", "        //\n".repeat(200), repeated(operator, 8)),
            ),
        );
    }
    let first = run_in(&["scan", "--json", "--level", "related"], &dir).stdout;
    for _ in 0..12 {
        assert!(first == run_in(&["scan", "--json", "--level", "related"], &dir).stdout);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unusable_input_exits_two_with_one_line_on_stderr() {
    let dir = temp_dir("bad-input");
    write(&dir, "broken.json", "not json");
    write(&dir, "Plain.txt", "text");
    let broken = dir.join("broken.json");
    let broken = broken.to_str().unwrap();
    let missing = dir.join("missing");
    let missing = missing.to_str().unwrap();
    let plain = dir.join("Plain.txt");
    let plain = plain.to_str().unwrap();
    let existing = format!("{FIXTURES}/pairs/Invoice.php");
    for args in [
        vec!["scan", missing],
        vec!["check", missing],
        vec!["check", &existing, "--root", missing],
        vec!["check", plain, "--root", FIXTURES],
        vec!["compare", missing, broken],
        vec!["compare", broken, broken],
    ] {
        let output = run(&args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {stderr}");
        assert_eq!(stderr.lines().count(), 1, "{args:?}: {stderr}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unreadable_file_is_reported_and_skipped() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("unreadable");
    write(&dir, "A.php", &function_file("A", &repeated("+", 6)));
    write(&dir, "B.php", &function_file("B", &repeated("+", 6)));
    write(
        &dir,
        "Locked.php",
        &function_file("Locked", &repeated("+", 6)),
    );
    std::fs::set_permissions(
        dir.join("Locked.php"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let output = run_in(&["scan", "--json"], &dir);
    std::fs::set_permissions(
        dir.join("Locked.php"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(output.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Locked.php"), "{stderr}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["groups"].as_array().unwrap().len(), 1);
}

#[test]
fn deeply_nested_source_does_not_overflow_the_stack() {
    let dir = temp_dir("deep");
    let sum = vec!["'x'"; 20_000].join(" . ");
    let body = format!("        $total = {sum};\n        $price = {sum};");
    write(&dir, "A.php", &function_file("A", &body));
    write(&dir, "B.php", &function_file("B", &body));
    let output = run_in(&["scan", "--json"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(!report["groups"].as_array().unwrap().is_empty());
}

#[test]
fn near_copy_of_very_common_code_is_matched_as_a_function() {
    let dir = temp_dir("common");
    let body: String = (0..30)
        .map(|index| repeated(OPERATORS[index % OPERATORS.len()], 1))
        .collect();
    for index in 0..120 {
        write(
            &dir,
            &format!("Copy{index}.php"),
            &function_file(&format!("Copy{index}"), &body),
        );
    }
    let near = dir.join("Near.php");
    write(
        &dir,
        "Near.php",
        &function_file("Near", &format!("{body}        $total += 1;\n")),
    );
    let output = text(&run(&[
        "check",
        near.to_str().unwrap(),
        "--root",
        dir.to_str().unwrap(),
    ]));
    std::fs::remove_dir_all(dir).unwrap();
    assert!(output.contains("  similar "), "{output}");
}

#[test]
fn check_lists_one_run_per_passage_and_caps_members() {
    let brew = format!("{FIXTURES}/passage/Brew.php");
    let output = text(&run(&["check", &brew, "--root", FIXTURES]));
    assert_eq!(output.matches("statements x").count(), 1, "{output}");

    let dir = temp_dir("check-cap");
    let passage: String = std::fs::read_to_string(brew)
        .unwrap()
        .lines()
        .skip(8)
        .take(12)
        .map(|line| format!("{line}\n"))
        .collect();
    for (index, operator) in OPERATORS.iter().enumerate() {
        write(
            &dir,
            &format!("Brew{index}.php"),
            &function_file(
                &format!("Brew{index}"),
                &format!("{passage}{}", repeated(operator, 40)),
            ),
        );
    }
    let query = dir.join("Brew9.php");
    let output = run(&[
        "check",
        query.to_str().unwrap(),
        "--root",
        dir.to_str().unwrap(),
        "--fail",
    ]);
    let out = text(&output);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(out.contains("+3 more"), "{out}");
    assert!(out.contains("Brew9.php"), "{out}");
}

#[test]
fn only_with_a_path_matching_no_file_is_an_error() {
    let output = run(&["scan", FIXTURES, "--only", "pairs/Typo.php"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(!output.stderr.is_empty());
}

#[test]
fn compare_refuses_reports_made_at_different_levels() {
    let dir = temp_dir("levels");
    let report = |level: &str| {
        let path = dir.join(format!("{level}.json"));
        std::fs::write(
            &path,
            run(&["scan", FIXTURES, "--json", "--level", level]).stdout,
        )
        .unwrap();
        path
    };
    let (exact, similar) = (report("exact"), report("similar"));
    let same = run(&[
        "compare",
        similar.to_str().unwrap(),
        similar.to_str().unwrap(),
    ]);
    let mixed = run(&[
        "compare",
        exact.to_str().unwrap(),
        similar.to_str().unwrap(),
    ]);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(same.status.code(), Some(0));
    assert_eq!(mixed.status.code(), Some(2));
    assert!(mixed.stdout.is_empty());
}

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
    ] {
        assert_eq!(groups_listing(&report, &pair).len(), 1, "{pair:?}");
    }
    let added = ["pairs/Ledger.php", "pairs/ExtraLine.php"];
    assert_eq!(groups_with(&report, "functions", &added).len(), 1);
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
    let similar = text(&run(&["scan", FIXTURES]));
    assert!(
        similar.contains("more groups with --level related"),
        "{similar}"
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
        let listed = report["groups"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|group| group["apart"].is_null() && group["removable"] != 0);
        for group in listed {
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
fn header_never_exceeds_the_sum_of_the_groups() {
    let report = scan_json(&[]);
    let removable: u64 = report["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["removable"].as_u64().unwrap())
        .sum();
    let header = text(&run(&["scan", FIXTURES, "--all"]));
    let total: u64 = header
        .split("~")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|number| number.parse().ok())
        .unwrap_or_else(|| panic!("{header}"));
    assert!(total <= removable, "{header}");
}

#[test]
fn totals_count_each_line_once() {
    let filter = "        foreach ($request->input('filters', []) as $field => $value) {\n            if (in_array($field, self::FILTERABLE, true)) {\n                $query->where($field, $value);\n            }\n        }\n        $sort = $request->input('sort', 'created_at');\n        $direction = $request->input('direction', 'desc');\n        $query->orderBy($sort, $direction);\n";
    let dir = temp_dir("count-once");
    write(&dir, "A.php", &listing("A"));
    write(&dir, "B.php", &listing("B"));
    for (class, before) in [
        (
            "C",
            "$rows = Row::all();\n$rows->prune();\n$rows->touch();\n",
        ),
        (
            "D",
            "$audit = Audit::open($id);\n$audit->seal();\n$audit->save();\n",
        ),
    ] {
        let body = format!("{before}{filter}        return $query->get();\n");
        write(
            &dir,
            &format!("{class}.php"),
            &format!(
                "<?php\n\nclass {class}\n{{\n    public function show($request, $query)\n    {{\n{body}    }}\n}}\n"
            ),
        );
    }
    let report: Value = serde_json::from_slice(&run_in(&["scan", "--json"], &dir).stdout).unwrap();
    let removable: Vec<_> = report["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| {
            (
                group["kind"].as_str().unwrap(),
                group["removable"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        removable,
        [("statements", 16), ("functions", 10)],
        "{report}"
    );

    let header = |args: &[&str]| text(&run_in(args, &dir));
    let full = header(&["scan", "--all"]);
    assert!(
        full.lines()
            .next()
            .unwrap()
            .contains("2 groups, ~22 removable lines"),
        "{full}"
    );

    let cut = full.find("[2 ").unwrap() + 260;
    let omitted = header(&["scan", "--budget", &cut.to_string()]);
    assert!(
        omitted.contains("# omitted 1 groups (~6 removable lines)"),
        "{omitted}"
    );

    let saved = dir.join("report.json");
    std::fs::write(&saved, run_in(&["scan", "--json"], &dir).stdout).unwrap();
    let compared = text(&run(&[
        "compare",
        saved.to_str().unwrap(),
        saved.to_str().unwrap(),
    ]));
    assert!(
        compared.contains("removable lines 22 -> 22 (+0)"),
        "{compared}"
    );
    std::fs::remove_dir_all(dir).unwrap();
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
fn small_copy_with_a_statement_removed_is_matched_as_a_function() {
    let dir = temp_dir("small");
    let body = |skipped: Option<usize>| -> String {
        (0..4)
            .filter(|index| Some(*index) != skipped)
            .map(|index| repeated(OPERATORS[index], 1))
            .collect()
    };
    write(&dir, "Whole.php", &function_file("Whole", &body(None)));
    write(&dir, "Cut.php", &function_file("Cut", &body(Some(1))));
    let report: Value =
        serde_json::from_str(&text(&run_in(&["scan", "--json", "--all"], &dir))).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        groups_with(&report, "functions", &["Whole.php", "Cut.php"]).len(),
        1,
        "{report}"
    );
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
fn check_lists_one_run_per_passage() {
    let brew = format!("{FIXTURES}/passage/Brew.php");
    let output = text(&run(&["check", &brew, "--root", FIXTURES]));
    assert_eq!(output.matches("statements x").count(), 1, "{output}");
}

#[test]
fn check_lists_three_members_of_a_repeated_passage() {
    let brew = std::fs::read_to_string(format!("{FIXTURES}/passage/Brew.php")).unwrap();
    let passage: String = brew
        .lines()
        .skip(9)
        .take(11)
        .map(|line| format!("{line}\n"))
        .collect();
    let cases: [(usize, usize, [&str; 3]); 3] = [
        (1, 5, ["Query", "Brew0", "Brew1"]),
        (3, 3, ["Query", "Brew0", "Brew1"]),
        (5, 1, ["Query", "Query", "Brew0"]),
    ];
    for (in_query, elsewhere, shown) in cases {
        let dir = temp_dir(&format!("check-cap-{in_query}"));
        for (index, operator) in OPERATORS[..elsewhere].iter().enumerate() {
            let body = format!("{passage}{}", repeated(operator, 40));
            let class = format!("Brew{index}");
            write(&dir, &format!("{class}.php"), &function_file(&class, &body));
        }
        let body: String = OPERATORS[5..5 + in_query]
            .iter()
            .map(|operator| format!("{passage}{}", repeated(operator, 40)))
            .collect();
        write(&dir, "Query.php", &function_file("Query", &body));
        let query = dir.join("Query.php");
        let output = run(&[
            "check",
            query.to_str().unwrap(),
            "--root",
            dir.to_str().unwrap(),
            "--fail",
        ]);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(output.status.code(), Some(1));
        let out = text(&output);
        let group: Vec<&str> = out
            .lines()
            .skip_while(|line| !line.starts_with("statements x6,"))
            .skip(1)
            .take_while(|line| line.starts_with("  "))
            .collect();
        assert_eq!(group.len(), 4, "{out}");
        for (line, class) in group.iter().zip(shown) {
            assert!(line.starts_with(&format!("  {class}.php:")), "{out}");
        }
        assert_eq!(group[3], "  +3 more", "{out}");
    }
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

const GIT_ENV: [(&str, &str); 2] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_SYSTEM", "/dev/null"),
];

const LISTING: &str = r#"<?php

namespace App\Http;

class CLASS
{
    public function index(Request $request)
    {
        $query = Model::query()->where('active', true);
        if ($request->has('search')) {
            $term = trim($request->input('search'));
            $query->where('name', 'like', "%{$term}%")->orWhere('slug', 'like', "%{$term}%");
        }
        foreach ($request->input('filters', []) as $field => $value) {
            if (in_array($field, self::FILTERABLE, true)) {
                $query->where($field, $value);
            }
        }
        $sort = $request->input('sort', 'created_at');
        $direction = $request->input('direction', 'desc');
        $query->orderBy($sort, $direction);
        $items = $query->paginate($request->input('per_page', 50));
        $this->log->info('listing', ['count' => $items->count(), 'user' => $request->user()->id]);

        return view('listing.index', ['items' => $items, 'sort' => $sort, 'direction' => $direction]);
    }
}
"#;

const FILLER: &str = r#"<?php

namespace App\Support;

class Helpers
{
    public function slug(string $title): string
    {
        $clean = preg_replace('/[^a-z0-9]+/i', '-', strtolower($title));
        return trim($clean, '-');
    }

    public function money(int $cents, string $currency = 'GBP'): string
    {
        $symbols = ['GBP' => '£', 'USD' => '$', 'EUR' => '€'];
        $value = number_format($cents / 100, 2);
        return ($symbols[$currency] ?? '') . $value;
    }

    public function chunked(array $items, int $size): array
    {
        $out = [];
        foreach (array_chunk($items, $size) as $index => $chunk) {
            $out[$index] = array_map(fn ($item) => $item['id'], $chunk);
        }
        return $out;
    }
}
"#;

const PAGE: &str = "$items = $query->paginate($request->input('per_page', 50));";
const FIXED_PAGE: &str = "$items = $query->paginate($request->input('per_page', 25));";
const SORT: &str = "$direction = $request->input('direction', 'desc');";

fn listing(class: &str) -> String {
    LISTING.replace("CLASS", class)
}

fn line_of(source: &str, needle: &str) -> usize {
    source
        .lines()
        .position(|line| line.contains(needle))
        .unwrap()
        + 1
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .envs(GIT_ENV)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn repo(name: &str) -> std::path::PathBuf {
    let dir = temp_dir(name);
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "Test"],
        &["config", "user.email", "test@example.com"],
        &["config", "commit.gpgsign", "false"],
    ] {
        git(&dir, args);
    }
    dir
}

fn commit(dir: &std::path::Path) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", "work"]);
}

fn project(name: &str, files: &[(&str, String)]) -> std::path::PathBuf {
    let dir = repo(name);
    write(&dir, "Filler.php", FILLER);
    for (file, contents) in files {
        std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        write(&dir, file, contents);
    }
    commit(&dir);
    dir
}

fn copies(classes: &[&str]) -> Vec<(&'static str, String)> {
    classes
        .iter()
        .map(|class| (&*format!("{class}.php").leak(), listing(class)))
        .collect()
}

fn edit(dir: &std::path::Path, file: &str, from: &str, to: &str) {
    let path = dir.join(file);
    let source = std::fs::read_to_string(&path).unwrap();
    assert!(source.contains(from), "{file} lacks {from}");
    std::fs::write(path, source.replacen(from, to, 1)).unwrap();
}

fn changed(dir: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lyrebird"))
        .arg("check")
        .args(args)
        .arg("--root")
        .arg(dir)
        .envs(GIT_ENV)
        .output()
        .unwrap()
}

fn span(class: &str) -> String {
    let source = listing(class);
    format!(
        "{}-{}",
        line_of(&source, "public function index"),
        source.lines().count() - 1
    )
}

fn finish(dir: std::path::PathBuf, output: &Output) -> String {
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(output.status.code(), Some(0));
    text(output)
}

#[test]
fn fixing_one_of_three_copies_lists_the_others_with_the_old_line() {
    let dir = project("changed-one", &copies(&["Alpha", "Beta", "Gamma"]));
    edit(&dir, "Alpha.php", PAGE, FIXED_PAGE);
    let out = finish(dir.clone(), &changed(&dir, &["--changed"]));
    let old = line_of(&listing("Beta"), PAGE);
    let span = span("Alpha");
    assert!(
        out.starts_with(&format!("Alpha.php:{span} index\n")),
        "{out}"
    );
    for other in ["Beta", "Gamma"] {
        let at = out.find(&format!(
            "  unchanged exact 1.00 {other}.php:{span} index\n"
        ));
        assert!(at.is_some(), "{out}");
    }
    assert_eq!(
        out.matches(&format!("    still has {old}: {PAGE}\n"))
            .count(),
        2
    );
    assert_eq!(out.lines().count(), 5, "{out}");
}

#[test]
fn fixing_every_copy_lists_nothing() {
    let dir = project("changed-all", &copies(&["Alpha", "Beta", "Gamma"]));
    for class in ["Alpha", "Beta", "Gamma"] {
        edit(&dir, &format!("{class}.php"), PAGE, FIXED_PAGE);
    }
    assert_eq!(
        finish(dir.clone(), &changed(&dir, &["--changed"])),
        "no unchanged copies to look at\n"
    );
}

#[test]
fn only_the_same_code_counts_as_still_having_the_old_line() {
    let mut files = copies(&["Alpha"]);
    files.push(("Beta.php", listing("Beta").replace("$query", "$builder")));
    files.push(("Gamma.php", listing("Gamma").replace("50", "100")));
    let dir = project("changed-same", &files);
    edit(&dir, "Alpha.php", PAGE, FIXED_PAGE);
    let out = finish(dir.clone(), &changed(&dir, &["--changed"]));
    assert_eq!(out.matches("still has").count(), 1, "{out}");
    assert!(out.contains("Beta.php"), "{out}");
    assert!(!out.contains("Gamma.php"), "{out}");
}

#[test]
fn a_line_that_only_moved_inside_the_edit_is_not_old_code() {
    let dir = project("changed-indent", &copies(&["Alpha", "Beta"]));
    let guarded = format!("if ($request->user()) {{\n            {SORT}\n        }}");
    edit(&dir, "Alpha.php", SORT, &guarded);
    let out = finish(dir.clone(), &changed(&dir, &["--changed"]));
    assert!(out.contains("Beta.php"), "{out}");
    assert!(!out.contains("still has"), "{out}");
}

#[test]
fn every_copy_with_the_old_line_is_listed_up_to_ten() {
    let classes = [
        "Alpha", "B1", "B2", "B3", "B4", "B5", "B6", "B7", "B8", "B9", "C1", "C2",
    ];
    let dir = project("changed-many", &copies(&classes));
    edit(&dir, "Alpha.php", PAGE, FIXED_PAGE);
    let out = finish(dir.clone(), &changed(&dir, &["--changed"]));
    assert_eq!(out.matches("still has").count(), 10, "{out}");
    assert!(out.contains("  +1 more\n"), "{out}");
}

#[test]
fn copies_without_the_old_line_are_listed_only_when_there_are_one_or_two() {
    let others = ["Beta", "Gamma", "Delta"];
    for (count, listed) in [(1, 1), (2, 2), (3, 0)] {
        let mut files = copies(&["Alpha"]);
        for class in &others[..count] {
            files.push((
                &*format!("{class}.php").leak(),
                listing(class).replace("50", "100"),
            ));
        }
        let dir = project("changed-weak", &files);
        edit(&dir, "Alpha.php", PAGE, FIXED_PAGE);
        let out = finish(dir.clone(), &changed(&dir, &["--changed"]));
        assert_eq!(out.matches("  unchanged ").count(), listed, "{out}");
    }
}

#[test]
fn flipping_a_keyword_is_a_change() {
    let dir = project("changed-keyword", &copies(&["Alpha", "Beta"]));
    let old = "$query = Model::query()->where('active', true);";
    edit(&dir, "Alpha.php", old, &old.replace("true", "false"));
    let out = finish(dir.clone(), &changed(&dir, &["--changed"]));
    assert!(out.contains(&format!("still has 9: {old}")), "{out}");
}

#[test]
fn an_added_guard_is_reported_on_the_sibling() {
    let dir = project("changed-guard", &copies(&["Alpha", "Beta"]));
    let guard = "        abort_unless($request->user()->can('list'), 403);\n";
    edit(&dir, "Alpha.php", SORT, &format!("{SORT}\n{guard}"));
    let out = finish(dir.clone(), &changed(&dir, &["--changed"]));
    let at = line_of(&listing("Beta"), SORT);
    assert!(
        out.contains(&format!("    same code at {at}: {SORT}\n")),
        "{out}"
    );
}

#[test]
fn edits_that_change_no_behaviour_report_nothing() {
    let comment = format!("// newest first\n        {SORT}");
    let reflowed = "\n\n            $direction  =  $request->input( 'direction',\n 'desc' );";
    for (from, to, all) in [
        (SORT, comment.as_str(), false),
        (SORT, reflowed, false),
        ("$sort", "$order", true),
    ] {
        let dir = project("changed-noop", &copies(&["Alpha", "Beta", "Gamma"]));
        let source = std::fs::read_to_string(dir.join("Alpha.php")).unwrap();
        let edited = if all {
            source.replace(from, to)
        } else {
            source.replacen(from, to, 1)
        };
        std::fs::write(dir.join("Alpha.php"), edited).unwrap();
        let out = finish(dir.clone(), &changed(&dir, &["--changed"]));
        assert_eq!(out, "no unchanged copies to look at\n", "{to}");
    }
}

#[test]
fn a_base_means_changes_since_the_branch_point() {
    let dir = project("changed-base", &copies(&["Alpha", "Beta"]));
    git(&dir, &["checkout", "-q", "-b", "topic"]);
    edit(&dir, "Alpha.php", PAGE, FIXED_PAGE);
    commit(&dir);
    git(&dir, &["checkout", "-q", "main"]);
    edit(&dir, "Beta.php", PAGE, FIXED_PAGE);
    commit(&dir);
    git(&dir, &["checkout", "-q", "topic"]);
    let committed = text(&changed(&dir, &["--changed"]));
    let since = text(&changed(&dir, &["--changed=main"]));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(committed, "no unchanged copies to look at\n");
    assert!(since.starts_with("Alpha.php:"), "{since}");
    assert!(since.contains("Beta.php"), "{since}");
    assert_eq!(since.lines().filter(|l| !l.starts_with(' ')).count(), 1);
}

#[test]
fn plain_changed_sees_staged_and_unstaged_edits() {
    let dir = project("changed-staged", &copies(&["Alpha", "Beta", "Gamma"]));
    edit(&dir, "Alpha.php", PAGE, FIXED_PAGE);
    git(&dir, &["add", "Alpha.php"]);
    edit(&dir, "Beta.php", "'created_at'", "'updated_at'");
    let out = finish(dir.clone(), &changed(&dir, &["--changed"]));
    assert!(out.contains("Alpha.php:"), "{out}");
    assert!(out.contains("Beta.php:"), "{out}");
}

#[test]
fn line_numbers_are_current_after_lines_were_added_above() {
    let dir = project("changed-shift", &copies(&["Alpha", "Beta", "Gamma"]));
    let above = "class";
    edit(&dir, "Alpha.php", above, "// one\n// two\nclass");
    edit(&dir, "Beta.php", above, "// one\n// two\n// three\nclass");
    edit(&dir, "Alpha.php", PAGE, FIXED_PAGE);
    let out = finish(dir.clone(), &changed(&dir, &["--changed"]));
    let (first, last) = span("Alpha")
        .split_once('-')
        .map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()))
        .unwrap();
    let old = line_of(&listing("Beta"), PAGE);
    assert!(
        out.starts_with(&format!("Alpha.php:{}-{} index\n", first + 2, last + 2)),
        "{out}"
    );
    assert!(
        out.contains(&format!("Beta.php:{}-{} index\n", first + 3, last + 3)),
        "{out}"
    );
    assert!(
        out.contains(&format!("Gamma.php:{first}-{last} index\n")),
        "{out}"
    );
    assert!(
        out.contains(&format!("still has {}: {PAGE}\n", old + 3)),
        "{out}"
    );
    assert!(out.contains(&format!("still has {old}: {PAGE}\n")), "{out}");
}

#[test]
fn fail_exits_one_only_for_a_stale_copy() {
    let mut weak = copies(&["Alpha"]);
    weak.push(("Gamma.php", listing("Gamma").replace("50", "100")));
    for (files, edits, code) in [
        (copies(&["Alpha", "Beta"]), true, 1),
        (weak, true, 0),
        (copies(&["Alpha", "Beta"]), false, 0),
    ] {
        let dir = project("changed-fail", &files);
        if edits {
            edit(&dir, "Alpha.php", PAGE, FIXED_PAGE);
        }
        let output = changed(&dir, &["--changed", "--fail"]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(output.status.code(), Some(code), "{}", text(&output));
    }
}

#[test]
fn bad_input_exits_two_with_one_line_on_stderr() {
    let plain = temp_dir("changed-plain");
    write(&plain, "Alpha.php", &listing("Alpha"));
    let dir = project("changed-errors", &copies(&["Alpha"]));
    let alpha = dir.join("Alpha.php");
    let alpha = alpha.to_str().unwrap();
    for (root, args) in [
        (&plain, vec!["--changed"]),
        (&dir, vec!["--changed=nowhere"]),
        (&dir, vec!["--changed=--output=x"]),
        (&dir, vec!["--changed", alpha]),
        (&dir, vec![]),
    ] {
        let output = changed(root, &args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {stderr}");
        assert_eq!(stderr.lines().count(), 1, "{args:?}: {stderr}");
        assert!(stderr.starts_with("error: "), "{stderr}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(plain).unwrap();
}

#[test]
fn a_root_inside_the_repository_only_sees_its_own_files() {
    let mut files: Vec<(&str, String)> = vec![("app/Filler.php", FILLER.to_string())];
    files.extend([
        ("app/Alpha.php", listing("Alpha")),
        ("app/Beta.php", listing("Beta")),
        ("lib/Delta.php", listing("Delta")),
    ]);
    let dir = project("changed-subdir", &files);
    edit(&dir, "app/Alpha.php", PAGE, FIXED_PAGE);
    edit(&dir, "lib/Delta.php", PAGE, FIXED_PAGE);
    let out = finish(dir.clone(), &changed(&dir.join("app"), &["--changed"]));
    assert!(out.starts_with("Alpha.php:"), "{out}");
    assert!(out.contains("Beta.php:") && !out.contains("Delta"), "{out}");
}

#[test]
fn unusual_git_settings_and_file_names_do_not_confuse_it() {
    let name = "Café Copy.php";
    let files = [(name, listing("Alpha")), ("Beta.php", listing("Beta"))];
    let dir = project("changed-hostile", &files);
    for args in [
        &["config", "diff.noprefix", "true"][..],
        &["config", "diff.mnemonicPrefix", "true"],
        &["config", "color.ui", "always"],
        &["config", "diff.external", "/usr/bin/false"],
        &["config", "diff.hostile.textconv", "/usr/bin/false"],
    ] {
        git(&dir, args);
    }
    write(&dir, ".gitattributes", "*.php diff=hostile\n");
    edit(&dir, name, PAGE, FIXED_PAGE);
    let out = finish(dir.clone(), &changed(&dir, &["--changed"]));
    assert!(
        out.starts_with(&format!("{name}:{} index\n", span("Alpha"))),
        "{out}"
    );
    assert!(
        out.contains("Beta.php:") && out.contains("still has"),
        "{out}"
    );
}

#[test]
fn changed_output_is_identical_between_runs() {
    let dir = project(
        "changed-determinism",
        &copies(&["Alpha", "Beta", "Gamma", "Delta"]),
    );
    edit(&dir, "Alpha.php", PAGE, FIXED_PAGE);
    edit(&dir, "Delta.php", SORT, "$direction = 'asc';");
    let first = changed(&dir, &["--changed"]).stdout;
    assert!(!first.is_empty());
    for _ in 0..8 {
        assert!(first == changed(&dir, &["--changed"]).stdout);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_difference_in_a_late_copy_is_not_called_identical() {
    let dir = temp_dir("late-difference");
    for (number, verb) in ["add", "add", "add", "add", "add", "remove"]
        .iter()
        .enumerate()
    {
        let body = format!("{}$this->log->record('{verb}');", repeated("+", 12));
        write(
            &dir,
            &format!("C{number}.php"),
            &function_file(&format!("C{number}"), &body),
        );
    }
    let output = text(&run(&["scan", dir.to_str().unwrap()]));
    assert!(output.contains("'add'|'remove'"), "{output}");
}

#[test]
fn differing_keywords_are_not_called_identical() {
    for (name, left, right) in [
        ("boolean", "true", "false"),
        ("cast", "(int) $price", "(string) $price"),
        ("operator", "$price and $quantity", "$price or $quantity"),
    ] {
        let dir = temp_dir(&format!("keyword-{name}"));
        for (class, value) in [("A", left), ("B", right)] {
            let sums: String = OPERATORS.iter().map(|sign| repeated(sign, 1)).collect();
            let body = format!("{sums}$this->paid = ({value});");
            write(&dir, &format!("{class}.php"), &function_file(class, &body));
        }
        let output = text(&run(&["scan", dir.to_str().unwrap()]));
        assert!(output.contains("differs: "), "{name}: {output}");
    }
}

#[cfg(unix)]
#[test]
fn unreadable_folder_is_reported() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("unreadable-folder");
    let secret = dir.join("secret");
    std::fs::create_dir(&secret).unwrap();
    let allow = |mode| {
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o000);
    let output = run(&["scan", dir.to_str().unwrap()]);
    allow(0o755);
    let warnings = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success());
    assert!(warnings.contains("secret"), "{warnings}");
}

#[cfg(unix)]
#[test]
fn output_problems_do_not_look_like_success() {
    let dir = temp_dir("output-problems");
    let shell = |script: &str| {
        Command::new("sh")
            .args(["-c", script, env!("CARGO_BIN_EXE_lyrebird"), FIXTURES])
            .current_dir(&dir)
            .output()
            .unwrap()
    };
    let full = shell("trap '' XFSZ; ulimit -f 0; \"$0\" scan \"$1\" --json > report.json");
    assert_eq!(full.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&full.stderr).contains("cannot write"));

    let closed = Command::new(env!("CARGO_BIN_EXE_lyrebird"))
        .args(["check", &format!("{FIXTURES}/pairs/Invoice.php")])
        .args(["--root", FIXTURES, "--fail"])
        .stdout(std::io::pipe().unwrap().1)
        .status()
        .unwrap();
    assert_eq!(closed.code(), Some(1));
}

fn passage_project(name: &str, passage: &str) -> std::path::PathBuf {
    let dir = temp_dir(name);
    for (class, operator) in [("A", "+"), ("B", "-"), ("C", "*")] {
        let sum = |terms| format!("$total = {};\n", vec!["$price"; terms].join(operator));
        let body = format!("{}{passage}{}", sum(60), sum(90));
        write(&dir, &format!("{class}.php"), &function_file(class, &body));
    }
    dir
}

const LOOKUP: &str = "$node = $tree->find($id);\n$label = $node->label();\n$owner = $node->owner();\n$seen = $owner->touch($label);\n";
const GUARD: &str = "if ($node === null) {\n    return $result->missing($id);\n}\n";

#[test]
fn removable_subtracts_what_a_merge_leaves_behind() {
    let class = "$all = new class {\n    function id() { return 1; }\n};\n";
    let closure = "$all = array_map(function ($item) {\n    return $item->id;\n}, $seen);\n";
    for (name, passage, removable) in [
        (
            "plain",
            format!(
                "{LOOKUP}$node->save();\n$tree->flush($id, 1);\n$owner->ping();\n$seen->log($node, $id);\n"
            ),
            9,
        ),
        (
            "early-return",
            format!("{LOOKUP}{GUARD}$node->save();\n"),
            0,
        ),
        (
            "guard-last",
            format!("$node = $tree->find($id);\n{GUARD}"),
            0,
        ),
        (
            "ends-in-return",
            format!("{LOOKUP}{GUARD}return $node;\n"),
            9,
        ),
        (
            "closure-return",
            format!("{LOOKUP}{closure}$node->save();\n"),
            9,
        ),
        (
            "method-return",
            format!("{LOOKUP}{class}$node->save();\n"),
            9,
        ),
    ] {
        let dir = passage_project(name, &passage);
        let report: Value =
            serde_json::from_slice(&run_in(&["scan", "--json"], &dir).stdout).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        let group = groups_listing(&report, &["A.php", "B.php", "C.php"])
            .into_iter()
            .find(|group| group["lines"] == passage.lines().count())
            .unwrap_or_else(|| panic!("{name}: {report}"));
        assert_eq!(group["removable"], removable, "{name}: {group}");
    }
}

#[test]
fn exact_function_matches_are_not_discounted() {
    let dir = temp_dir("exact-functions");
    for class in ["A", "B"] {
        let body: String = OPERATORS.iter().map(|o| repeated(o, 3)).collect();
        write(&dir, &format!("{class}.php"), &function_file(class, &body));
    }
    let report: Value = serde_json::from_slice(&run_in(&["scan", "--json"], &dir).stdout).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let exact = &report["groups"][0];
    assert_eq!(exact["kind"], "functions");
    // Not discounted for being loose: only the trait and its two `use` lines come off.
    let lines = exact["lines"].as_u64().unwrap();
    assert_eq!(exact["removable"], lines - 10);
}

#[test]
fn groups_that_save_nothing_are_counted_and_listed_only_with_all() {
    let dir = passage_project(
        "nothing",
        &format!("$node = $tree->find($id);\n{GUARD}$node->save();\n"),
    );
    let short = text(&run_in(&["scan"], &dir));
    let full = text(&run_in(&["scan", "--all"], &dir));
    std::fs::remove_dir_all(dir).unwrap();
    assert!(!short.contains("A.php"), "{short}");
    assert!(short.contains("1 more group saves no lines"), "{short}");
    assert!(full.contains("A.php"), "{full}");
    assert!(!full.contains("saves no lines"), "{full}");
}

#[test]
fn compare_refuses_reports_from_different_versions() {
    let dir = temp_dir("versions");
    let report = scan_json(&[]);
    let mut other = report.clone();
    other["version"] = "0.0.1".into();
    let mut unversioned = report.clone();
    unversioned.as_object_mut().unwrap().remove("version");
    write(&dir, "now.json", &report.to_string());
    write(&dir, "other.json", &other.to_string());
    write(&dir, "unversioned.json", &unversioned.to_string());
    let path = |name: &str| dir.join(name).to_str().unwrap().to_string();
    for old in ["other.json", "unversioned.json"] {
        let output = run(&["compare", &path(old), &path("now.json")]);
        assert_eq!(output.status.code(), Some(2), "{old}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("different versions"), "{stderr}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hidden_groups_leave_no_gap_in_the_numbers() {
    let dir = passage_project(
        "numbers",
        &format!("$node = $tree->find($id);\n{GUARD}$node->save();\n"),
    );
    let body: String = OPERATORS.iter().map(|o| repeated(o, 2)).collect();
    let extra: String = (0..30)
        .map(|n| format!("if ($id > {n}) {{ $tree->log($node); }}\n"))
        .collect();
    write(&dir, "Short.php", &function_file("Short", &body));
    write(
        &dir,
        "Long.php",
        &function_file("Long", &format!("{body}{extra}")),
    );
    let out = text(&run_in(&["scan", "--level", "related"], &dir));
    std::fs::remove_dir_all(dir).unwrap();
    assert!(
        out.contains("more group saves no lines") && out.contains("] related"),
        "{out}"
    );
    let numbers: Vec<&str> = out
        .lines()
        .filter_map(|line| line.strip_prefix('[')?.split(' ').next())
        .collect();
    let expected: Vec<String> = (1..=numbers.len()).map(|n| n.to_string()).collect();
    assert_eq!(numbers, expected, "{out}");
}

#[test]
fn the_next_level_count_matches_what_all_would_list() {
    let dir = temp_dir("next-level");
    for (class, extra) in [("A", ""), ("B", " $quantity->save();")] {
        let body: String = OPERATORS
            .iter()
            .map(|o| repeated(o, 1).trim().to_string())
            .collect();
        write(
            &dir,
            &format!("{class}.php"),
            &function_file(class, &format!("{body}{extra}")),
        );
    }
    let exact = text(&run_in(&["scan", "--all", "--level", "exact"], &dir));
    let similar: Value = serde_json::from_slice(&run_in(&["scan", "--json"], &dir).stdout).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(similar["groups"][0]["removable"], 0, "{similar}");
    assert!(
        exact.contains("1 more groups with --level similar"),
        "{exact}"
    );
}

const USE_QUEUE: &str = "export function useQueue(options: Options): Queue {
  const items = ref<Item[]>([]);
  const failed = ref<string | null>(null);

  const flush = async (): Promise<void> => {
    const batch = items.value.filter((item) => item.ready);
    if (batch.length === 0) {
      return;
    }
    const response = await api.send(options.url, { batch, token: options.token });
    failed.value = response.ok ? null : response.reason;
    items.value = items.value.slice(batch.length);
  };

  return { items, failed, flush };
}
";

fn renamed(source: &str) -> String {
    [
        ("items", "jobs"),
        ("failed", "broken"),
        ("batch", "ready"),
        ("response", "reply"),
    ]
    .iter()
    .fold(source.to_string(), |text, (from, to)| {
        text.replace(from, to)
    })
}

fn vue(script: &str) -> String {
    format!(
        "<template>\n  <p :class=\"name\">{{{{ if (a) {{ }} }}}}</p>\n</template>\n\n<script setup lang=\"ts\">\n{script}</script>\n\n<style>\np {{ color: red }}\n</style>\n"
    )
}

fn spans(report: &Value) -> Vec<Vec<String>> {
    report["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| {
            group["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| {
                    format!(
                        "{}:{}-{} {}",
                        m["path"].as_str().unwrap(),
                        m["start"],
                        m["end"],
                        m["name"].as_str().unwrap()
                    )
                })
                .collect()
        })
        .collect()
}

fn scan_dir(dir: &std::path::Path, extra: &[&str]) -> Value {
    let mut args = vec!["scan", "--json"];
    args.extend(extra);
    serde_json::from_slice(&run_in(&args, dir).stdout).unwrap()
}

#[test]
fn renamed_copies_match_across_typescript_javascript_and_vue() {
    let dir = temp_dir("typescript");
    write(&dir, "a.ts", USE_QUEUE);
    write(&dir, "b.tsx", &renamed(USE_QUEUE));
    write(&dir, "c.vue", &vue(&renamed(USE_QUEUE)));
    let report = scan_dir(&dir, &[]);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        spans(&report)[0],
        [
            "a.ts:1-16 useQueue",
            "b.tsx:1-16 useQueue",
            "c.vue:6-21 useQueue"
        ]
    );
}

#[test]
fn functions_are_named_by_what_holds_them() {
    let dir = temp_dir("named");
    let body = USE_QUEUE
        .split_once("> => ")
        .unwrap()
        .1
        .split_once("\n\n")
        .unwrap()
        .0;
    for (file, source) in [
        ("a.ts", format!("const flush = async () => {body}\n")),
        (
            "b.ts",
            format!("export default {{ send: async () => {body} }};\n"),
        ),
        (
            "c.ts",
            format!("class Queue {{ drain = async () => {body} }}\n"),
        ),
        ("d.ts", format!("onMounted(async () => {body});\n")),
    ] {
        write(&dir, file, &source);
    }
    let report = scan_dir(&dir, &[]);
    std::fs::remove_dir_all(dir).unwrap();
    let names: Vec<String> = spans(&report)[0]
        .iter()
        .map(|s| s.split_once(' ').unwrap().1.to_string())
        .collect();
    assert_eq!(names, ["flush", "send", "drain", "callback"]);
}

#[test]
fn a_called_function_counts_as_a_name_and_a_variable_does_not() {
    let call = |function: &str, variable: &str| {
        let line = format!("{function}({variable}, {variable}.id);\n");
        format!(
            "export function run({variable}: Item) {{\n{}}}\n",
            line.repeat(2)
        )
    };
    for (function, variable, same) in [("save", "other", true), ("drop", "item", false)] {
        let dir = temp_dir("called");
        write(&dir, "a.ts", &call("save", "item"));
        write(&dir, "b.ts", &call(function, variable));
        write(&dir, "c.ts", &call("save", "item"));
        let report = scan_dir(&dir, &[]);
        std::fs::remove_dir_all(dir).unwrap();
        let b_matches = spans(&report)
            .iter()
            .flatten()
            .any(|span| span.starts_with("b.ts"));
        assert_eq!(b_matches, same, "{function} {variable}: {report}");
    }
}

#[test]
fn a_function_never_matches_one_inside_it() {
    let dir = temp_dir("nested");
    let inner = USE_QUEUE.replace("export function useQueue", "function inner");
    write(
        &dir,
        "a.ts",
        &format!(
            "export function outer(options: Options) {{\n{inner}\nreturn inner(options);\n}}\n"
        ),
    );
    for level in ["exact", "similar", "related"] {
        assert_eq!(
            spans(&scan_dir(&dir, &["--level", level])),
            Vec::<Vec<String>>::new(),
            "{level}"
        );
    }
    let file = dir.join("a.ts");
    let checked = run(&[
        "check",
        file.to_str().unwrap(),
        "--root",
        dir.to_str().unwrap(),
    ]);
    write(&dir, "b.ts", USE_QUEUE);
    let with_copy = spans(&scan_dir(&dir, &[]));
    std::fs::remove_dir_all(dir).unwrap();
    assert!(text(&checked).contains("no matches"), "{}", text(&checked));
    assert_eq!(with_copy[0].len(), 2, "{with_copy:?}");
    assert!(with_copy[0][1].starts_with("b.ts:1-16"), "{with_copy:?}");
}

#[test]
fn frontend_tests_and_minified_files_are_skipped_unless_checked() {
    let dir = temp_dir("frontend-skips");
    for name in ["a.ts", "a.test.ts", "a.spec.ts", "a.min.js"] {
        write(&dir, name, USE_QUEUE);
    }
    std::fs::create_dir(dir.join("node_modules")).unwrap();
    write(&dir.join("node_modules"), "b.ts", USE_QUEUE);
    let bundle = USE_QUEUE.replace('\n', " ");
    write(&dir, "bundle-D23ksy47.mjs", &bundle);
    write(
        &dir,
        "icon.vue",
        &format!("<template><path d=\"{}\" /></template>", "M1 2".repeat(400)),
    );
    let report = scan_dir(&dir, &[]);
    let file = dir.join("a.test.ts");
    let checked = text(&run(&[
        "check",
        file.to_str().unwrap(),
        "--root",
        dir.to_str().unwrap(),
    ]));
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(report["files"], 2, "a.ts and icon.vue: {report}");
    assert!(
        checked.contains("exact 1.00 a.ts:1-16 useQueue"),
        "{checked}"
    );
}

/// Compilers such as dart2js write short lines on average and a few enormous ones.
#[test]
fn a_file_with_one_enormous_line_counts_as_minified() {
    for (length, files) in [(20_000, 2), (20_001, 1)] {
        let dir = temp_dir(&format!("long-line-{length}"));
        let table = format!("// {}\n", "x".repeat(length - 3));
        write(
            &dir,
            "compiled.js",
            &format!("{USE_QUEUE}{}{table}", "\n".repeat(200)),
        );
        write(&dir, "own.js", USE_QUEUE);
        let report = scan_dir(&dir, &[]);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(report["files"], files, "longest line {length}: {report}");
    }
}

#[test]
fn files_with_a_versioned_banner_or_in_a_locale_folder_are_skipped() {
    let dir = temp_dir("copied-in");
    let own = format!("/*!\n * SPDX-License-Identifier: AGPL-3.0-or-later\n */\n{USE_QUEUE}");
    let late = format!("{}/*! Lib v1.2.3 */\n{USE_QUEUE}", "\n".repeat(12));
    write(
        &dir,
        "bundled.js",
        &format!("/*! Lib v1.2.3 | MIT */\n{USE_QUEUE}"),
    );
    write(
        &dir,
        "preserved.ts",
        &format!("/**\n * @license Lib 2.0.1\n */\n{USE_QUEUE}"),
    );
    write(&dir, "own.js", &own);
    write(&dir, "late.js", &late);
    write(&dir, "plain.js", USE_QUEUE);
    for folder in ["l10n", "components"] {
        std::fs::create_dir(dir.join(folder)).unwrap();
        for name in ["da.js", "es_MX.js", "index.js"] {
            write(&dir.join(folder), name, USE_QUEUE);
        }
    }
    let report = scan_dir(&dir, &["--all"]);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        report["files"], 7,
        "own, late, plain, 3 in components, l10n/index: {report}"
    );
}

#[test]
fn a_fix_in_one_vue_file_names_the_copy_in_another() {
    let script = vue(USE_QUEUE);
    let dir = project(
        "changed-vue",
        &[("A.vue", script.clone()), ("B.vue", script)],
    );
    edit(
        &dir,
        "A.vue",
        "batch.length === 0",
        "batch.length < options.minimum",
    );
    let out = finish(dir.clone(), &changed(&dir, &["--changed"]));
    assert!(
        out.contains("unchanged") && out.contains("B.vue:6-21 useQueue"),
        "{out}"
    );
    assert!(
        out.contains("still has 12: if (batch.length === 0) {"),
        "{out}"
    );
}

#[test]
fn passages_outside_functions_are_listed_without_a_name_and_imports_are_ignored() {
    let dir = temp_dir("top-level");
    let body = "const form = useForm({ title: '', brand: null });
const open = ref<boolean>(false);
const total = computed(() => form.brand?.members.length ?? 0);
watch(open, () => form.reset());
defineExpose({ open, total, submit: form.submit });";
    let imports: String = (0..9)
        .map(|n| format!("import Item{n} = App.Data.Item{n};\n"))
        .collect();
    for (file, name) in [("a.vue", "first"), ("b.vue", "second")] {
        let script = format!("{imports}track('{name}', {name}.value.id);\n{body}\n");
        let source = vue(&script).replace(
            "<script setup",
            "<script generic=\"T extends Record<string, Item>\" setup",
        );
        write(&dir, file, &source);
    }
    let out = text(&run_in(&["scan", "--all"], &dir));
    std::fs::remove_dir_all(dir).unwrap();
    assert!(out.contains("  a.vue:15-20\n  b.vue:15-20\n"), "{out}");
    assert_eq!(out.matches("a.vue").count(), 1, "{out}");
}

const PAGER: &str = "<div v-if=\"rows.last_page > 1\" class=\"pager\" style=\"color: grey\">
  <button type=\"button\" class=\"link\" :disabled=\"!rows.previous\" @click=\"goTo(rows.previous)\">
    <ChevronLeft class=\"small\" />
    Previous
  </button>
  <span title=\"Where you are\">Page {{ rows.current_page }} of {{ rows.last_page }}</span>
  <button type=\"button\" class=\"link\" :disabled=\"!rows.next\" @click=\"goTo(rows.next)\">
    Next
    <ChevronRight class=\"small\" />
  </button>
</div>
";

const TITLES: &str = "<my-title :level=\"1\" size=\"big\" :wide=\"true\">Posts</my-title>
<sub-title :rank=\"2\" shade=\"soft\" :tall=\"true\">All of them</sub-title>
<search-box placeholder=\"Find\" :delay=\"3\" rounded autofocus />
";

fn template(markup: &str) -> String {
    format!(
        "<script setup lang=\"ts\">\ndefineProps<{{ rows: Page }}>();\n</script>\n\n<template>\n{markup}</template>\n"
    )
}

fn pages(name: &str, markup: &[(&str, String)]) -> std::path::PathBuf {
    let dir = temp_dir(name);
    for (file, markup) in markup {
        write(&dir, file, &template(markup));
    }
    dir
}

#[test]
fn copied_markup_matches_after_edits() {
    for (edit, from, to) in [
        ("value", "rows", "posts"),
        ("text", "Previous\n", "Go back\n"),
        ("class", "class=\"link\"", "class=\"link big\""),
        ("attribute", " style=\"color: grey\"", ""),
        (
            "element",
            "  <span title",
            "  <hr class=\"line\" />\n  <span title",
        ),
    ] {
        let dir = pages(
            "markup-edits",
            &[
                ("a.vue", PAGER.to_string()),
                ("b.vue", format!("{TITLES}{}", PAGER.replace(from, to))),
            ],
        );
        let report = scan_dir(&dir, &["--level", "similar"]);
        std::fs::remove_dir_all(dir).unwrap();
        let end = 19 + usize::from(edit == "element");
        assert_eq!(
            spans(&report),
            [[
                "a.vue:6-16 <div>".to_string(),
                format!("b.vue:9-{end} <div>")
            ]],
            "{edit}"
        );
        assert_eq!(report["groups"][0]["kind"], "elements", "{edit}");
    }
}

#[test]
fn markup_that_is_not_plain_html_is_read_to_its_end() {
    for (name, inside) in [
        ("void name", "<Link to=\"/a\"><b>In</b></Link>\n"),
        (
            "auto-closed name",
            "<Option><Option><i>In</i></Option></Option>\n",
        ),
        ("block in a paragraph", "<p><div><b>In</b></div></p>\n"),
        (
            "svg name html calls void",
            "<image><title>In</title></image>\n",
        ),
        (
            "comparison",
            "<b>{{ a < b && c > d ? '</div>' : `<i>` }}</b>\n",
        ),
        ("ampersand", "<b>Terms & conditions &copy; a&b</b>\n"),
        ("stray angle", "<b>1 < 2</b>\n"),
        ("braces in an attribute", "<b title=\"{{ name\">In</b>\n"),
        (
            "angle in an attribute",
            "<b :a=\"x > 1 && y < '</b>'\">In</b>\n",
        ),
        ("commented out", "<!-- <div> {{ it's -->\n"),
        (
            "nested template",
            "<template #cell=\"{ row }\"><b>{{ row }}</b></template>\n",
        ),
    ] {
        let block = PAGER.replace("  <span", &format!("  {inside}  <span"));
        let dir = pages(
            "not-html",
            &[
                ("a.vue", block.clone()),
                ("b.vue", format!("<h1>B</h1>\n{block}")),
            ],
        );
        let report = scan_dir(&dir, &[]);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            spans(&report),
            [["a.vue:6-17 <div>", "b.vue:7-18 <div>"]],
            "{name}"
        );
    }
}

#[test]
fn an_element_ends_at_its_own_closing_tag() {
    let hold = |tag: &str, markup: &str| {
        markup
            .replace("<div", &format!("<{tag}"))
            .replace("</div", &format!("</{tag}"))
    };
    for (tag, inside) in [
        ("Link", ""),
        ("p", "  <section>In</section>\n"),
        ("q-card", "  {{ open ? '</q-card>' : '' }}\n"),
        ("q-card", "  {{ a <b }}\n  1 <2\n"),
    ] {
        let block = hold(tag, PAGER).replace("  <span", &format!("{inside}  <span"));
        let dir = pages(
            "own-closing-tag",
            &[
                ("a.vue", block.clone()),
                ("b.vue", format!("<h1>B</h1>\n{block}")),
            ],
        );
        let report = scan_dir(&dir, &[]);
        std::fs::remove_dir_all(dir).unwrap();
        let end = 16 + inside.lines().count();
        assert_eq!(
            spans(&report),
            [[
                format!("a.vue:6-{end} <{tag}>"),
                format!("b.vue:7-{} <{tag}>", end + 1)
            ]],
            "{inside}"
        );
    }
}

#[test]
fn punctuation_in_text_is_only_text() {
    for text in ["Terms & conditions", "1 < 2", "a <- b", "{{ a && b < c }}"] {
        let dir = pages(
            "punctuation",
            &[
                ("a.vue", PAGER.replace("Next", "More")),
                (
                    "b.vue",
                    format!("<h1>B</h1>\n{}", PAGER.replace("Next", text)),
                ),
            ],
        );
        let report = scan_dir(&dir, &["--level", "exact"]);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            spans(&report),
            [["a.vue:6-16 <div>", "b.vue:7-17 <div>"]],
            "{text}"
        );
    }
}

#[test]
fn a_void_tag_does_not_hold_what_follows_it() {
    let dir = pages(
        "void-tag",
        &[
            ("a.vue", format!("<h1>A</h1>\n<hr>\n{PAGER}")),
            ("b.vue", format!("<hr>\n{PAGER}<b :b=\"1\">B</b>\n")),
        ],
    );
    let report = scan_dir(&dir, &["--level", "exact"]);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(report["groups"][0]["kind"], "siblings", "{report}");
}

#[test]
fn different_icons_are_not_copies() {
    let icon = |name: &str| {
        let paths: String = (0..8)
            .map(|n| format!("    <path d=\"M{n} {name}\" stroke-width=\"{n}\" />\n"))
            .collect();
        format!(
            "<div><svg viewBox=\"0 0 24 24\" class=\"{name}\">\n  <g>\n{paths}  </g>\n</svg></div>\n"
        )
    };
    let dir = pages("icons", &[("a.vue", icon("star")), ("b.vue", icon("moon"))]);
    let report = scan_dir(&dir, &[]);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(spans(&report), Vec::<Vec<String>>::new());
}

#[test]
fn templates_do_not_change_how_scripts_match() {
    let evidence = |markup: &str| {
        let dir = temp_dir("weights");
        write(&dir, "a.ts", USE_QUEUE);
        write(&dir, "b.ts", USE_QUEUE);
        write(&dir, "c.vue", &format!("<template>\n{markup}</template>\n"));
        let dir_report = scan_dir(&dir, &["--level", "related"]);
        std::fs::remove_dir_all(dir).unwrap();
        let group = dir_report["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|group| group["kind"] == "functions")
            .unwrap()
            .clone();
        (group["evidence"].clone(), dir_report["functions"].clone())
    };
    let rows: String = (0..30)
        .map(|n| format!("<ul id=\"list{n}\">\n  <li>{n}</li>\n</ul>\n"))
        .collect();
    assert_eq!(evidence(""), evidence(&rows));
}

#[test]
fn an_element_never_matches_one_inside_it() {
    let wrapped = format!("<section>\n<div>\n{PAGER}</div>\n</section>\n");
    let dir = pages("wrapped", &[("a.vue", wrapped)]);
    let report = scan_dir(&dir, &["--level", "related", "--all"]);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(spans(&report), Vec::<Vec<String>>::new());
}

#[test]
fn check_lists_copied_markup_once_at_its_outermost_element() {
    let wrapped = format!("<section>\n<p>\n{PAGER}{PAGER}{PAGER}</p>\n</section>\n");
    let dir = pages(
        "markup-check",
        &[("a.vue", wrapped.clone()), ("b.vue", wrapped)],
    );
    let file = dir.join("a.vue");
    let out = text(&run(&[
        "check",
        file.to_str().unwrap(),
        "--root",
        dir.to_str().unwrap(),
    ]));
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        out,
        "a.vue:6-42 <section>\n  exact 1.00 b.vue:6-42 <section>\na.vue:8-18 <div>\n  exact 1.00 a.vue:19-29 <div>\n  exact 1.00 a.vue:30-40 <div>\n"
    );
}

#[test]
fn a_template_fix_names_the_copy_that_still_has_the_old_line() {
    let block = PAGER.replace(
        " class=\"link\" :disabled",
        "\n    :class=\"[\n      'link',\n      { active: rows.open },\n    ]\"\n    :disabled",
    );
    for (from, to, expected) in [
        (
            "@click=\"goTo(rows.next)\"",
            "@click.prevent=\"goTo(rows.next)\"",
            "still has 23: :disabled=\"!rows.next\" @click=\"goTo(rows.next)\">",
        ),
        (
            "{ active: rows.open },",
            "{ active: rows.ready },",
            "still has 11: { active: rows.open },",
        ),
    ] {
        let copy = format!("<h1>B</h1>\n{block}");
        let dir = project(
            "markup-changed",
            &[("A.vue", template(&block)), ("B.vue", template(&copy))],
        );
        edit(&dir, "A.vue", from, to);
        let output = changed(&dir, &["--changed", "--fail"]);
        assert_eq!(output.status.code(), Some(1));
        std::fs::remove_dir_all(dir).unwrap();
        let out = text(&output);
        assert!(out.contains(expected), "{out}");
        assert_eq!(out.matches("B.vue").count(), 1, "{out}");
    }
}

#[test]
fn markup_nested_differently_is_not_called_identical() {
    let moved = PAGER
        .replace("  </button>\n  <span", "  <span")
        .replace("</span>\n", "</span>\n  </button>\n");
    let dir = pages(
        "nested-differently",
        &[
            ("a.vue", format!("{PAGER}{TITLES}")),
            ("b.vue", format!("{TITLES}{moved}")),
        ],
    );
    let report = scan_dir(&dir, &["--level", "exact"]);
    std::fs::remove_dir_all(dir).unwrap();
    let whole = spans(&report)
        .concat()
        .contains(&"a.vue:6-16 <div>".to_string());
    assert!(!whole, "{report}");
}

#[test]
fn slots_are_not_offered_as_components_but_their_contents_are() {
    let slots: String = ["#left", "#right", "v-slot:top", "#[name]"]
        .iter()
        .map(|slot| {
            format!(
                "<template {slot}=\"row\">\n<Cell :row=\"row\" size=\"big\" wide />\n</template>\n"
            )
        })
        .collect();
    let names = |slots: &str| {
        let dir = pages(
            "slots",
            &["a", "b", "c", "d"].map(|page| {
                let name = format!("{page}.vue");
                let rest = format!(
                    "<Grid :{page}=\"1\">\n<template #body>\n{PAGER}</template>\n{slots}</Grid>\n"
                );
                (&*name.leak(), format!("<{page} />\n{rest}"))
            }),
        );
        let report = scan_dir(&dir, &["--level", "exact"]);
        std::fs::remove_dir_all(dir).unwrap();
        report["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| format!("{} {}", group["kind"], group["members"][0]["name"]))
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&slots), [r#""elements" "<div>""#]);
}

#[test]
fn using_a_component_again_is_not_a_copy_but_repeating_a_plain_element_is() {
    let found = |tag: &str| {
        let attributes: String = (0..7).map(|n| format!("  data-{n}=\"{n}\"\n")).collect();
        let used = format!("<{tag}\n{attributes}/>\n");
        let dir = pages(
            "single-use",
            &["a.vue", "b.vue", "c.vue"]
                .map(|page| (page, format!("<{}>\n{used}</{}>\n", &page[..1], &page[..1]))),
        );
        let report = scan_dir(&dir, &[]);
        std::fs::remove_dir_all(dir).unwrap();
        report["groups"].as_array().unwrap().len()
    };
    assert_eq!(["DetailsFields", "details-fields"].map(found), [0, 0]);
    assert_eq!(found("input"), 1);
}

const GO_TO: &str = "function goTo(url: string | null) {
  if (!url) {
    return;
  }
  loading.value = true;
  track('page', { url, from: window.location.href });
  router.get(url, {}, { preserveScroll: true, preserveState: true });
}
";

fn paged(name: &str) -> String {
    let arguments = vec!["1"; name.len()].join(", ");
    let script = format!("load({arguments});\n{GO_TO}");
    template(&PAGER.replace("rows", name)).replace("</script>", &format!("{script}</script>"))
}

#[test]
fn a_component_copied_in_template_and_script_is_one_finding() {
    let dir = temp_dir("components");
    for name in ["posts", "topics", "players", "messages"] {
        write(&dir, &format!("{name}.vue"), &paged(name));
    }
    let report = scan_dir(&dir, &[]);
    let out = text(&run_in(&["scan"], &dir));
    let id = ids(&dir, &[]).remove(0);
    assert!(dismiss(&dir, &[&id]).status.success());
    let dismissed = ids(&dir, &[]);
    std::fs::remove_file(dir.join(DISMISSED)).unwrap();
    write(&dir, "script-only.ts", GO_TO);
    let apart = scan_dir(&dir, &[]);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(dismissed.is_empty(), "{dismissed:?}");

    let groups = report["groups"].as_array().unwrap();
    let kinds = |groups: &[Value]| -> Vec<String> {
        let kind = |group: &Value| group["kind"].as_str().unwrap().to_string();
        groups.iter().map(kind).collect()
    };
    assert_eq!(kinds(groups), ["components"], "{report}");
    assert_eq!(groups[0]["members"].as_array().unwrap().len(), 8);
    assert!(out.contains(" components x4, 19 lines each"), "{out}");
    assert!(
        out.contains("  messages.vue:4-11 goTo, 15-25 <div>\n"),
        "{out}"
    );
    assert!(
        out.contains("template differs: messages|players|posts|topics, script identical"),
        "{out}"
    );
    let mut separate = kinds(apart["groups"].as_array().unwrap());
    separate.sort();
    assert_eq!(separate, ["elements", "functions"], "{apart}");
}

#[test]
fn a_part_inside_another_part_is_counted_once() {
    let dir = temp_dir("nested-parts");
    let wrapped = |name: &str, between: &str| {
        let inner = PAGER.replace("rows", "page").repeat(2);
        paged(name).replace(
            &PAGER.replace("rows", name),
            &format!("<section class=\"{name}\">\n{between}{inner}{TITLES}</section>\n"),
        )
    };
    let own = |name: &str| -> String {
        (0..45)
            .map(|n| format!("<my-{} :row=\"{name}{}\" />\n", n % 9, n % 15))
            .collect()
    };
    for name in ["post", "topic"] {
        write(&dir, &format!("{name}.vue"), &wrapped(name, &own(name)));
    }
    let report = scan_dir(&dir, &["--all"]);
    std::fs::remove_dir_all(dir).unwrap();
    let group = &report["groups"][0];
    assert_eq!(group["kind"], "components", "{report}");
    assert_eq!(group["lines"], 8 + 11, "{report}");
}

/// Written to disk as bytes that are not valid UTF-8.
const NOT_TEXT: &str =
    "// \0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";

#[test]
fn markup_savings_charge_for_a_component_its_props_and_every_use() {
    let rows = |read: &str| -> String {
        (0..20)
            .map(|n| format!("  <li class=\"row\" title=\"Row {n}\"><b {read}>{n}</b></li>\n"))
            .collect()
    };
    let list = |name: &str, read: &str| {
        format!(
            "<ul class=\"list\" title=\"{name}\">\n{}</ul>\n",
            rows(read)
        )
    };
    let script =
        |line: &str, page: &str| format!("<script setup>\n{line}\nload{page}();\n</script>\n");
    let lines = 22 + 22;
    for (name, pages, removable) in [
        // <template>, </template>, and an import and a tag in each of three files.
        (
            "no state",
            ["", "", ""].map(|_| (list("L", "hidden"), "")),
            lines - 2 - 3 - 3,
        ),
        // A script, defineProps and one prop on top.
        (
            "one name used ten times",
            ["posts", "topics", "players"]
                .map(|page| (list("L", &format!(":key=\"{page}.id\"")), "")),
            lines - 8 - 3 - 3,
        ),
        (
            "the same state read ten times",
            ["", "", ""].map(|_| (list("L", ":key=\"page.id\" @click=\"page.go('x')\""), "")),
            lines - 8 - 3 - 3,
        ),
        (
            "three props need a tag over several lines",
            ["A", "B", "C"]
                .map(|page| (list(page, ":key=\"page.id\" @click=\"go(id => id)\""), "")),
            lines - 10 - 3 - 3 * 5,
        ),
        (
            "names every template can use",
            ["", "", ""].map(|_| {
                let read = ":href=\"encodeURIComponent('x')\" @click=\"isNaN(Symbol(1))\"";
                (list("L", read), "")
            }),
            lines - 2 - 3 - 3,
        ),
        (
            "bytes that are not text before the markup",
            ["", "", ""].map(|_| {
                let last = "title=\"Row 19\"";
                let read = format!("{last} :key=\"page.id\"");
                (list("L", "hidden").replace(last, &read), NOT_TEXT)
            }),
            lines - 8 - 3 - 3,
        ),
        (
            "an import that moves out with the markup",
            ["", "", ""].map(|_| (list("L", ":key=\"fa\""), "import { fa } from 'icons';")),
            lines - 2 - 3 - 3 + 2,
        ),
    ] {
        let dir = temp_dir("markup-cost");
        for (page, (markup, line)) in ["A", "B", "C"].iter().zip(&pages) {
            let script = script(line, page);
            let source = format!("{script}<template>\n<{page}>\n{markup}</{page}>\n</template>\n");
            let invalid = source
                .bytes()
                .map(|byte| if byte == 0 { 0xff } else { byte });
            std::fs::write(
                dir.join(format!("{page}.vue")),
                invalid.collect::<Vec<u8>>(),
            )
            .unwrap();
        }
        let report = scan_dir(&dir, &["--level", "exact"]);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            report["groups"][0]["removable"], removable,
            "{name}: {report}"
        );
    }
}

fn wrapped_copies(markup: &[String]) -> Value {
    let dir = temp_dir("wrapped-copies");
    for (n, markup) in markup.iter().enumerate() {
        let loads = vec!["1"; n + 1].join(", ");
        let source = format!(
            "<template>\n<page-{n} :p{n}=\"1\">\n{markup}</page-{n}>\n</template>\n<script setup>\nload({loads});\n</script>\n"
        );
        write(&dir, &format!("{n}.vue"), &source);
    }
    let report = scan_dir(&dir, &[]);
    std::fs::remove_dir_all(dir).unwrap();
    report
}

#[test]
fn a_short_block_copied_often_saves_lines_and_a_few_lines_count_as_none() {
    let button = "<my-trigger>\n  <my-button\n    size=\"small\"\n    tone=\"muted\"\n  >\n    Actions\n  </my-button>\n</my-trigger>\n";
    let on_one_line = button
        .replace("\n    size", " size")
        .replace("\n    tone", " tone")
        .replace("\n  >", ">");
    for (button, copies, lines) in [
        (on_one_line, 3, 0),
        (button.to_string(), 12, 11 * 8 - 2 - 12 - 12),
    ] {
        let report = wrapped_copies(&vec![button; copies]);
        assert_eq!(report["groups"][0]["removable"], lines, "{report}");
    }
}

#[test]
fn loose_markup_matches_count_for_less() {
    let cell = |n: usize| format!("  <td class=\"cell\" title=\"Cell\"><b>{n}</b></td>\n");
    let row = |extra: &str| {
        let cells: Vec<String> = (0..24).map(cell).collect();
        format!(
            "<tr>\n{}{extra}{}</tr>\n",
            cells[..12].concat(),
            cells[12..].concat()
        )
    };
    let extra: String = (0..6)
        .map(|n| format!("  <my-{n} :a{n}=\"1\" :b{n}=\"2\" :c{n}=\"3\" />\n"))
        .collect();
    let report = wrapped_copies(&[row(""), row(&extra)]);
    let group = &report["groups"][0];
    let similarity = group["similarity"].as_f64().unwrap();
    let (shared, cost) = (27.0, 2.0 + 2.0 + 2.0);
    assert!(similarity < 0.9, "{report}");
    assert_eq!(
        group["removable"],
        ((shared - cost) * similarity).round(),
        "{report}"
    );
}

#[test]
fn common_tags_that_line_up_by_chance_save_nothing() {
    let shared: String = (0..24)
        .map(|n| format!("  <td class=\"cell\" title=\"Cell\"><b>{n}</b></td>\n"))
        .collect();
    let row = |page: &str| {
        let own: String = (0..10)
            .map(|n| format!("  <td class=\"cell\" :{page}{n}=\"1\" :{page}x{n}=\"2\" />\n"))
            .collect();
        format!("<tr>\n{shared}{own}</tr>\n")
    };
    let report = wrapped_copies(&[row("a"), row("b")]);
    let group = &report["groups"][0];
    let (wrapper, head, next, close) = (3.0, 1.0 + 24.0 * 6.0, 2.0, 1.0);
    let share = (head + next) / (wrapper + head + 10.0 * 4.0 + close);
    let saving = (38.0_f64 * share).round() - 6.0;
    let similarity = group["similarity"].as_f64().unwrap();
    assert_eq!(
        group["removable"],
        (saving * similarity).round(),
        "{report}"
    );
}

#[test]
fn equal_groups_stay_in_the_order_their_files_were_read() {
    let dir = temp_dir("ties");
    let function = |name: &str, operator: &str| {
        let line = |n: usize| {
            let sum = vec![format!("$b->{name}{n}"); n + 2].join(operator);
            format!("    $a = {sum};\n")
        };
        let body: String = (0..8).map(line).collect();
        format!("function {name}($b) {{\n{body}}}\n")
    };
    let [first, second, third] = [("first", "+"), ("second", "-"), ("third", "*")]
        .map(|(name, operator)| function(name, operator));
    write(&dir, "a.php", &format!("<?php\n{first}{second}{third}"));
    write(&dir, "b.php", &format!("<?php\n{first}{third}"));
    write(&dir, "c.php", &format!("<?php\n{second}"));
    let report = scan_dir(&dir, &["--level", "exact"]);
    std::fs::remove_dir_all(dir).unwrap();
    let groups = report["groups"].as_array().unwrap().iter();
    let names: Vec<&Value> = groups.map(|group| &group["members"][0]["name"]).collect();
    assert_eq!(names, ["first", "second", "third"], "{report}");
}

#[test]
fn a_component_is_called_identical_only_when_all_of_it_is() {
    let dir = temp_dir("partly-identical");
    let last: String = (0..12)
        .map(|n| format!("  <dd class=\"item\" title=\"T{n}\">{{{{ page.item{n} }}}}</dd>\n"))
        .collect();
    for name in ["posts", "topics", "players"] {
        let alike = PAGER.replace("rows", "page").repeat(2);
        let renamed = format!("<dl>\n{}</dl>\n", last.replace("page", name));
        let source = paged(name).replace(
            &PAGER.replace("rows", name),
            &format!("{alike}<{name} />\n{renamed}"),
        );
        write(&dir, &format!("{name}.vue"), &source);
    }
    let report = scan_dir(&dir, &["--level", "exact"]);
    std::fs::remove_dir_all(dir).unwrap();
    let group = &report["groups"][0];
    assert_eq!(group["kind"], "components", "{report}");
    let differs = group["differs"].as_str().unwrap();
    assert!(
        differs.starts_with("template differs: players|posts|topics"),
        "{report}"
    );
}
#[test]
fn only_real_script_tags_start_vue_code() {
    let plain = vue(USE_QUEUE);
    for (name, from, to) in [
        (
            "comment",
            "<template>\n",
            "<template><!-- was in <script> `once` -->\n",
        ),
        (
            "component",
            "<template>\n",
            "<template><scripts-list title=\"`\" />\n",
        ),
        (
            "self-closing",
            "<script setup",
            "<script src=\"x.js\" /> ` <script setup",
        ),
        (
            "single-quotes",
            "<script setup",
            "<script data-x='a>`b' setup",
        ),
    ] {
        let dir = temp_dir(&format!("script-{name}"));
        write(&dir, "a.vue", &plain);
        let odd = plain.replacen(from, to, 1);
        assert_ne!(odd, plain, "{name}");
        write(&dir, "b.vue", &odd);
        let report = scan_dir(&dir, &[]);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(report["groups"][0]["similarity"], 1.0, "{name}: {report}");
        assert_eq!(
            spans(&report)[0],
            ["a.vue:6-21 useQueue", "b.vue:6-21 useQueue"],
            "{name}"
        );
        assert_eq!(report["groups"][0]["differs"], "identical", "{name}");
    }
}

// Ten lines, so three copies save 2 x 10 = 20 and a trait for them costs 8 + 3 = 11.
const LABEL: &str = "    public function label($user)
    {
        $first = trim($user->first);
        $last = trim($user->last);
        $name = $first.' '.$last;
        if ($name === ' ') {
            return 'Nobody';
        }
        return strtoupper($name);
    }
";

fn class_of(namespace: &str, class: &str, head: &str, body: &str) -> String {
    format!("<?php\n\nnamespace {namespace};\n\n{head}\nclass {class}\n{{\n{body}}}\n")
}

/// Classes A, B and C in `App`, each holding `method`.
fn holders(method: &str) -> Vec<(String, String)> {
    ["A", "B", "C"]
        .map(|class| (format!("{class}.php"), class_of("App", class, "", method)))
        .into()
}

fn scanned(name: &str, files: &[(String, String)]) -> (Value, String) {
    let dir = temp_dir(name);
    for (file, contents) in files {
        write(&dir, file, contents);
    }
    let report = serde_json::from_slice(&run_in(&["scan", "--json"], &dir).stdout).unwrap();
    let out = text(&run_in(&["scan", "--all"], &dir));
    std::fs::remove_dir_all(dir).unwrap();
    (report, out)
}

fn trait_groups(report: &Value) -> Vec<&Value> {
    report["groups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|group| group["trait_classes"].is_u64())
        .collect()
}

#[test]
fn identical_methods_are_priced_as_a_trait() {
    let (report, out) = scanned("trait", &holders(LABEL));
    assert_eq!(report["groups"].as_array().unwrap().len(), 1, "{report}");
    assert_eq!(report["groups"][0]["removable"], 9, "{report}");
    assert!(
        out.contains("identical, move into a trait used by 3 classes"),
        "{out}"
    );
    assert!(out.contains("  A.php:8-17 label\n"), "{out}");
}

#[test]
fn a_class_in_another_namespace_costs_an_import() {
    let mut files = holders(LABEL);
    files[2].1 = class_of("App\\Other", "C", "", LABEL);
    let (report, _) = scanned("trait-namespace", &files);
    assert_eq!(report["groups"][0]["removable"], 8, "{report}");
}

#[test]
fn a_method_too_small_for_the_matcher_is_still_found() {
    let method = "    public function name()\n    {\n        return $this->name;\n    }\n";
    let classes = ["A", "B", "C", "D", "E", "F"];
    let files: Vec<(String, String)> = classes
        .map(|class| (format!("{class}.php"), class_of("App", class, "", method)))
        .into();
    let (report, _) = scanned("trait-small", &files);
    assert_eq!(trait_groups(&report).len(), 1, "{report}");
    assert_eq!(
        report["groups"][0]["removable"],
        5 * 4 - (8 + 6),
        "{report}"
    );
}

#[test]
fn methods_shared_by_the_same_classes_go_into_one_trait() {
    // Each 8 lines: alone, one copy saved does not pay the 10 lines a trait costs.
    let method = |name: &str| {
        format!(
            "    public function {name}($order)\n    {{\n        $lines = $order->{name}();\n        $total = $lines->sum('price');\n        $tax = $total * 0.2;\n        $order->save();\n        return $total + $tax;\n    }}\n"
        )
    };
    let body = method("net") + &method("gross");
    let files: Vec<(String, String)> = ["A", "B"]
        .map(|class| (format!("{class}.php"), class_of("App", class, "", &body)))
        .into();
    let (report, out) = scanned("trait-shared", &files);
    let groups = trait_groups(&report);
    assert_eq!(groups.len(), 1, "{report}");
    assert_eq!(groups[0]["removable"], 16 - 10, "{report}");
    assert!(out.contains("x2, 16 lines each"), "{out}");
    assert!(out.contains("  A.php:8-15 net, 16-23 gross\n"), "{out}");
}

#[test]
fn a_trait_that_does_not_pay_is_not_suggested() {
    let files: Vec<(String, String)> = holders(LABEL).into_iter().take(2).collect();
    let (report, out) = scanned("two-copies", &files);
    assert!(trait_groups(&report).is_empty(), "{report}");
    // 10 lines saved against 8 + 2 to write the trait and use it.
    assert_eq!(report["groups"][0]["removable"], 0, "{report}");
    assert!(!out.contains("trait"), "{out}");
}

#[test]
fn a_trait_saving_under_five_lines_is_not_suggested() {
    // Two copies of an L line method save L and cost 10.
    for (entries, removable) in [(9, 0), (10, 5)] {
        // One statement, so there is nothing repeated inside the method.
        let body: String = (0..entries)
            .map(|entry| format!("            'part{entry}' => $order->part{entry},\n"))
            .collect();
        let method = format!(
            "    public function sum($order)\n    {{\n        return [\n{body}        ];\n    }}\n"
        );
        let files: Vec<(String, String)> = holders(&method).into_iter().take(2).collect();
        let (report, _) = scanned(&format!("floor-{entries}"), &files);
        assert_eq!(
            report["groups"][0]["removable"], removable,
            "{entries}: {report}"
        );
        assert_eq!(
            trait_groups(&report).len(),
            usize::from(removable > 0),
            "{report}"
        );
    }
}

#[test]
fn only_safe_copies_are_called_a_trait_move() {
    let with = |method: &str| holders(method);
    let edited = |at: usize, contents: String| {
        let mut files = holders(LABEL);
        files[at].1 = contents;
        files
    };
    let changed =
        |from: &str, to: &str| edited(2, class_of("App", "C", "", &LABEL.replace(from, to)));
    let building = LABEL.replace("return 'Nobody';", "return new Guest();");
    let mut imported = holders(&building);
    imported[2].1 = class_of("App", "C", "use App\\Other\\Guest;\n", &building);
    let mut elsewhere = holders(&building);
    elsewhere[2].1 = class_of("App\\Other", "C", "", &building);
    let mut clashing = edited(
        2,
        class_of("App", "C", "", &format!("    use Shouts;\n\n{LABEL}")),
    );
    clashing.push((
        "Shouts.php".to_string(),
        "<?php\n\nnamespace App;\n\ntrait Shouts\n{\n    public function label($user)\n    {\n        return 'HEY';\n    }\n}\n"
            .to_string(),
    ));
    let logs =
        "    public function logs()\n    {\n        return $this->hasMany(Log::class);\n    }\n";
    let chaining = LABEL.replace(
        "return strtoupper($name);",
        "return $this->logs()->where('by', $name);",
    );
    let mut inherited: Vec<(String, String)> = ["A", "B", "C"]
        .map(|class| {
            (
                format!("{class}.php"),
                format!(
                    "<?php\n\nnamespace App;\n\nclass {class} extends Model\n{{\n{chaining}}}\n"
                ),
            )
        })
        .into();
    inherited.push(("Model.php".to_string(), class_of("App", "Model", "", logs)));
    let anonymous: Vec<(String, String)> = ["A", "B", "C"]
        .map(|class| {
            (
                format!("{class}.php"),
                format!("<?php\n\nreturn new class\n{{\n{LABEL}}};\n"),
            )
        })
        .into();
    for (name, files) in [
        (
            "visibility",
            changed("public function", "protected function"),
        ),
        (
            "static",
            changed("public function", "public static function"),
        ),
        ("another-import", imported),
        ("another-namespace", elsewhere),
        ("name-from-a-trait", clashing),
        (
            "constructor",
            with(&LABEL.replace("label(", "__construct(")),
        ),
        (
            "relation",
            with(&LABEL.replace(
                "return strtoupper($name);",
                "return $this->belongsTo(User::class, $name);",
            )),
        ),
        (
            "relation-return-type",
            with(&LABEL.replace("label($user)", "label($user): HasMany")),
        ),
        ("relation-chain", with(&format!("{chaining}{logs}"))),
        ("inherited-relation-chain", inherited),
        ("anonymous-class", anonymous),
    ] {
        let (report, _) = scanned(&format!("unsafe-{name}"), &files);
        assert!(
            trait_groups(&report).iter().all(|group| group["members"]
                .as_array()
                .unwrap()
                .iter()
                .all(|member| member["name"] == "logs")),
            "{name}: {report}"
        );
    }
}

#[test]
fn typescript_methods_are_not_called_a_trait_move() {
    let method = LABEL
        .replace("public function label($user)", "label($user)")
        .replace('$', "")
        .replace("->", ".")
        .replace(".' '.", " + ' ' + ");
    let files: Vec<(String, String)> = ["A", "B", "C"]
        .map(|class| {
            (
                format!("{class}.ts"),
                format!("class {class} {{\n{method}}}\n"),
            )
        })
        .into();
    let (report, _) = scanned("trait-typescript", &files);
    assert!(!report["groups"].as_array().unwrap().is_empty(), "{report}");
    assert!(trait_groups(&report).is_empty(), "{report}");
}

fn method(signature: &str) -> String {
    format!("    {signature}\n    {{\n        return 1;\n    }}\n")
}

fn class(header: &str, members: &[String]) -> String {
    format!("<?php\n\n{header}\n{{\n{}}}\n", members.concat())
}

fn public(name: &str) -> String {
    method(&format!("public function {name}()"))
}

fn unused_repo(name: &str, files: &[(&str, String)]) -> std::path::PathBuf {
    let dir = repo(name);
    for (file, contents) in files {
        std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        write(&dir, file, contents);
    }
    git(&dir, &["add", "-A"]);
    dir
}

/// Like `unused_repo`, with every class named once elsewhere, so only its methods can be listed.
fn unused_repo_of_methods(name: &str, files: &[(&str, String)]) -> std::path::PathBuf {
    let dir = unused_repo(name, files);
    let named: Vec<String> = files
        .iter()
        .flat_map(|(_, contents)| contents.lines())
        .filter_map(|line| {
            let line = line
                .trim_start_matches("abstract ")
                .trim_start_matches("final ");
            let rest = line
                .strip_prefix("class ")
                .or_else(|| line.strip_prefix("trait "))?;
            rest.split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .map(str::to_string)
        })
        .collect();
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    write(&dir, "docs/classes.md", &named.join("\n"));
    git(&dir, &["add", "-A"]);
    dir
}

/// The names `unused` lists, in the order it lists them.
fn listed_unused(output: &Output) -> Vec<String> {
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    text(output)
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.split_once(' ').unwrap().1.to_string())
        .collect()
}

#[test]
fn unused_lists_methods_and_functions_nothing_refers_to() {
    let dir = unused_repo(
        "unused-plain",
        &[
            (
                "app/Price.php",
                class(
                    "class Price",
                    &[
                        public("totalled"),
                        public("trimZeros"),
                        "    // see mentionedInComment\n".to_string(),
                        public("mentionedInComment"),
                    ],
                ),
            ),
            (
                "app/helpers.php",
                "<?php\n\nfunction round_down($value)\n{\n    $value = floor($value);\n\n    return $value;\n}\n\n(new Price)->totalled();\n"
                    .to_string(),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    let root = dir.canonicalize().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        text(&output),
        format!(
            "# lyrebird {} unused {}: 3 functions, ~14 lines that nothing in this repo refers to. Callers outside it are not checked.\n\
             app/helpers.php:3-8 round_down\n\
             app/Price.php:9-12 Price::trimZeros\n\
             app/Price.php:14-17 Price::mentionedInComment\n",
            env!("CARGO_PKG_VERSION"),
            root.display()
        )
    );
}

#[test]
fn unused_counts_any_mention_in_a_text_file() {
    let names = [
        "fromBlade",
        "fromPublishedView",
        "fromYaml",
        "fromTest",
        "fromString",
        "from_kebab_case",
        "fromUntracked",
        "onlyInVendor",
    ];
    let dir = unused_repo(
        "unused-mentions",
        &[
            ("app/Report.php", class("class Report", &names.map(public))),
            (
                "resources/views/a.blade.php",
                "{{ $report->fromBlade() }}\n".to_string(),
            ),
            (
                "resources/views/vendor/mail/b.blade.php",
                "{{ $report->fromPublishedView() }}\n".to_string(),
            ),
            ("config.yaml", "call: fromYaml\n".to_string()),
            (
                "tests/ReportTest.php",
                format!(
                    "<?php\n\n$report->fromTest();\n\n{}",
                    "function helperInTests()\n{\n    return 1;\n}\n"
                ),
            ),
            (
                "routes/web.php",
                "<?php\n\nRoute::get('report@fromString');\nRoute::view('From-Kebab-Case');\n"
                    .to_string(),
            ),
            (
                "vendor/acme/lib.php",
                format!(
                    "<?php\n\n$report->onlyInVendor();\n\n{}",
                    "function insideVendor()\n{\n    return 1;\n}\n"
                ),
            ),
        ],
    );
    write(&dir, "new.js", "report.fromUntracked()\n");
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["Report::onlyInVendor"]);
}

#[test]
fn unused_leaves_alone_what_a_framework_or_string_may_call() {
    let named = ["__invoke"];
    let dir = unused_repo(
        "unused-excused",
        &[
            ("app/Named.php", class("class Named", &named.map(public))),
            (
                "app/Marked.php",
                class(
                    "class Marked",
                    &[
                        method("#[Computed]\n    public function grandTotal()"),
                        method("protected function fullName(): Attribute"),
                        "    protected $colour;\n".to_string(),
                        public("getColour"),
                        "    private $scheme_id;\n".to_string(),
                        public("getSchemeId"),
                        "    abstract public function neverWritten();\n".to_string(),
                    ],
                ),
            ),
            (
                "app/ByVariable.php",
                class(
                    "class ByVariable",
                    &[
                        public("stepOne"),
                        "    public function __invoke($step) { return $this->{$step}(); }\n"
                            .to_string(),
                    ],
                ),
            ),
            (
                "app/ByCallback.php",
                class(
                    "class ByCallback",
                    &[
                        public("stepTwo"),
                        "    public function __invoke($step) { return call_user_func([$this, $step]); }\n"
                            .to_string(),
                    ],
                ),
            ),
            (
                "app/Contracted.php",
                class(
                    "class Contracted implements Arrayable",
                    &[public("jsonShape")],
                ),
            ),
            (
                "app/BaseScreen.php",
                class("class BaseScreen extends Component", &[]),
            ),
            (
                "app/Screen.php",
                class(
                    "class Screen extends BaseScreen",
                    &[
                        method("protected function hiddenHook()"),
                        public("exportSheet"),
                    ],
                ),
            ),
            ("app/menu.php", "<?php\n\n$menu = ['export'];\n".to_string()),
            ("app/title.php", "<?php\n\n$title = 'label'.$name;\n".to_string()),
            (
                "app/Renderer.php",
                class(
                    "class Renderer",
                    &[
                        "    public function __invoke($kind) { $method = 'render'.ucfirst($kind); return $this->widgets->$method(); }\n"
                            .to_string(),
                        "    public function __clone() { return method_exists($this, \"draw{$this->kind}\"); }\n"
                            .to_string(),
                        // Too short to say which methods are meant: `get` would hide every getter.
                        "    public function __get($field) { $getter = 'get'.$field; return $this->$getter(); }\n"
                            .to_string(),
                    ],
                ),
            ),
            (
                "app/Widgets.php",
                class("class Widgets", &[public("renderTable"), public("drawChart")]),
            ),
            (
                "app/Policy.php",
                class("class Policy", &["    protected $allowed_hosts;\n".to_string()]),
            ),
            (
                "app/StrictPolicy.php",
                class("class StrictPolicy extends Policy", &[public("getAllowedHosts")]),
            ),
            (
                "app/Shared/Headers.php",
                class("class Headers", &["    protected $max_age;\n".to_string()]),
            ),
            (
                "app/Headers.php",
                class(
                    "class Headers extends \\App\\Shared\\Headers",
                    &[public("getMaxAge")],
                ),
            ),
            (
                "app/BaseRules.php",
                class("class BaseRules extends Validator", &[]),
            ),
            (
                "app/Rules.php",
                class("class Rules extends BaseRules", &[public("validateUniqueSlug")]),
            ),
            ("app/form.php", "<?php\n\n$rules = 'required|uniqueSlug:4';\n".to_string()),
            (
                "overrides/acme/Platform.php",
                class("class Platform", &[public("columnSql")]),
            ),
            // A dependency's subclass: the dependency calls what it likes, except private methods.
            (
                "app/AppKernel.php",
                class(
                    "class AppKernel extends Kernel",
                    &[
                        public("registerBundles"),
                        method("protected function configureRoutes()"),
                        method("private function forgottenByKernel()"),
                    ],
                ),
            ),
            // A trait from outside says nothing about who calls the class's own methods.
            (
                "app/Recipe.php",
                class(
                    "class Recipe",
                    &["    use HasFactory;\n".to_string(), public("cookTime")],
                ),
            ),
            (
                "app/schema.php",
                "<?php\n\nfunction version_137($pdo)\n{\n    return 1;\n}\n".to_string(),
            ),
            (
                "app/migrate.php",
                "<?php\n\ncall_user_func('App\\Schema\\version_'.$i, $pdo);\n"
                    .to_string(),
            ),
            (
                "app/Listeners/Audit.php",
                class("class Audit", &[public("whenShipped")]),
            ),
            (
                "database/migrations/create.php",
                class("class Create", &[public("reverseIt")]),
            ),
            (
                "classes.txt",
                "Named Marked ByVariable ByCallback Contracted Screen Renderer Widgets \
                 StrictPolicy Rules Platform AppKernel Recipe Audit Create Plain\n"
                    .to_string(),
            ),
            // Controls: each is one step away from a rule above and is still reported.
            (
                "app/Base.php",
                class("class Base", &[]),
            ),
            (
                "app/Plain.php",
                class(
                    "class Plain extends Base",
                    &[
                        method("protected function quietHelper()"),
                        public("exportRows"),
                        // `'render'.` builds `renderX`, not `rendered`.
                        public("rendered"),
                        // Joined to a variable in a file that calls nothing by a built name.
                        public("labelText"),
                    ],
                ),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        listed_unused(&output),
        [
            "AppKernel::forgottenByKernel",
            "Plain::quietHelper",
            "Plain::exportRows",
            "Plain::rendered",
            "Plain::labelText",
            "Recipe::cookTime"
        ]
    );
}

/// A dependency that declares some methods and builds, or asks for, the names of others.
fn framework() -> Vec<(&'static str, String)> {
    vec![
        (
            "vendor/fw/src/Model.php",
            class(
                "namespace Illuminate\\Database\\Eloquent;\n\nclass Model",
                &[
                    public("getRouteKey"),
                    public("resolveRouteBinding"),
                    public("getKeyName"),
                    public("getTable"),
                    public("toArray"),
                    method(
                        "public function find($key, $scope)\n    {\n        return $this->{'get'.$key.'Attribute'}() . $this->{'scope'.$scope}();\n    }\n    public function noop()",
                    ),
                ],
            ),
        ),
        (
            "vendor/fw/src/Command.php",
            class(
                "namespace Illuminate\\Console;\n\nclass Command",
                &[
                    method("protected function interact()"),
                    method(
                        "public function run()\n    {\n        return $this->laravel->call([$this, 'handle']);\n    }\n    public function noop()",
                    ),
                ],
            ),
        ),
        (
            "vendor/fw/src/Component.php",
            class(
                "namespace Livewire;\n\nclass Component",
                &[method(
                    "public function hooks($name)\n    {\n        $this->callTraitHook('hydrate');\n        $this->callTraitHook('queryString');\n        return $this->{'updated'.$name}();\n    }\n    public function noop()",
                )],
            ),
        ),
        (
            "vendor/fw/src/ListRecords.php",
            class(
                "namespace Filament\\Resources\\Pages;\n\nclass ListRecords",
                &[public("getHeaderWidgets")],
            ),
        ),
        (
            "vendor/fw/src/ShouldQueue.php",
            class(
                "namespace Illuminate\\Contracts\\Queue;\n\ninterface ShouldQueue",
                &[],
            ),
        ),
        (
            "vendor/fw/src/Worker.php",
            class(
                "namespace Illuminate\\Queue;\n\nclass Worker",
                &[method(
                    "public function run($job)\n    {\n        return method_exists($job, 'retryUntil');\n    }\n    public function noop()",
                )],
            ),
        ),
        (
            "vendor/fw/src/WebhookController.php",
            class(
                "namespace Laravel\\Cashier\\Http\\Controllers;\n\nclass WebhookController",
                &[method(
                    "public function webhook($type)\n    {\n        return $this->{'handle'.$type}();\n    }\n    public function noop()",
                )],
            ),
        ),
        (
            "vendor/fw/src/Authenticatable.php",
            class(
                "namespace Illuminate\\Foundation\\Auth;\n\nclass User",
                &[public("getAuthIdentifier")],
            ),
        ),
        (
            "vendor/fw/src/HasApiTokens.php",
            class(
                "namespace Laravel\\Sanctum;\n\ntrait HasApiTokens",
                &[public("currentAccessToken")],
            ),
        ),
        (
            "vendor/fw/src/RegistersUsers.php",
            class(
                "namespace Illuminate\\Foundation\\Auth;\n\ntrait RegistersUsers",
                &[public("showRegistrationForm")],
            ),
        ),
        (
            "vendor/backpack/crud/src/HasForm.php",
            class(
                "namespace Backpack\\CRUD;\n\ntrait HasForm",
                &[method(
                    "public function forms($operation)\n    {\n        return [$this->{'get'.$operation.'Form'}(), $this->{'post'.$operation.'Form'}()];\n    }\n    public function noop()",
                )],
            ),
        ),
    ]
}

fn with_framework(files: Vec<(&'static str, String)>) -> Vec<(&'static str, String)> {
    [framework(), files].concat()
}

fn sorted(mut listed: Vec<String>) -> Vec<String> {
    listed.sort();
    listed
}

#[test]
fn unused_lists_a_models_own_methods_but_not_what_the_installed_framework_calls() {
    let model = "use Illuminate\\Database\\Eloquent\\Model;\n\n";
    let dir = unused_repo_of_methods(
        "unused-hooks-model",
        &with_framework(vec![
            (
                "app/Post.php",
                class(
                    &format!("{model}class Post extends Model"),
                    &[
                        public("getRouteKey"),
                        public("reindex"),
                        method("protected function tidyUp()"),
                        // PHP ignores capitals, so Eloquent finds this for `->avatar`.
                        public("getAvatarattribute"),
                        public("getAvatarPath"),
                        public("scopeRecent"),
                        public("scopeNever"),
                    ],
                ),
            ),
            ("docs/words.md", "avatar recent\n".to_string()),
            (
                "app/BaseModel.php",
                class(&format!("{model}class BaseModel extends Model"), &[]),
            ),
            (
                "app/Order.php",
                class(
                    "class Order extends BaseModel",
                    &[public("resolveRouteBinding"), public("recount")],
                ),
            ),
            // The other ways of writing the same parent.
            (
                "app/Aliased.php",
                class(
                    "use Illuminate\\Database\\Eloquent\\Model as Eloquent;\n\nclass Aliased extends Eloquent",
                    &[public("getKeyName"), public("aliasedOwn")],
                ),
            ),
            (
                "app/Partial.php",
                class(
                    "use Illuminate\\Database\\{Eloquent};\n\nclass Partial extends Eloquent\\Model",
                    &[public("getTable"), public("partialOwn")],
                ),
            ),
            (
                "app/Written.php",
                class(
                    "class Written extends \\Illuminate\\Database\\Eloquent\\Model",
                    &[public("toArray"), public("writtenOwn")],
                ),
            ),
            // The app's own `Command` does not hide that this one is Laravel's, and what it asks
            // for by name comes with it.
            ("app/Bus/Command.php", class("class Command", &[])),
            (
                "app/Sync.php",
                class(
                    "use Illuminate\\Console\\Command;\n\nclass Sync extends Command",
                    &[
                        method("protected function interact()"),
                        public("handle"),
                        public("syncedOwn"),
                    ],
                ),
            ),
        ]),
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        sorted(listed_unused(&output)),
        [
            "Aliased::aliasedOwn",
            "Order::recount",
            "Partial::partialOwn",
            "Post::getAvatarPath",
            "Post::reindex",
            "Post::scopeNever",
            "Post::tidyUp",
            "Sync::syncedOwn",
            "Written::writtenOwn"
        ]
    );
}

#[test]
fn unused_knows_a_traits_hooks_from_the_classes_that_use_it() {
    let dir = unused_repo_of_methods(
        "unused-hooks-trait",
        &with_framework(vec![
            (
                "app/HasWidgets.php",
                class(
                    "trait HasWidgets",
                    &[public("getHeaderWidgets"), public("widgetRows")],
                ),
            ),
            (
                "app/ListOrders.php",
                class(
                    "use Filament\\Resources\\Pages\\ListRecords;\n\nclass ListOrders extends ListRecords",
                    &["    use HasWidgets;\n".to_string()],
                ),
            ),
            (
                "app/Retries.php",
                class(
                    "trait Retries",
                    &[public("retryUntil"), public("retryNote")],
                ),
            ),
            (
                "app/Ship.php",
                class(
                    "use Illuminate\\Contracts\\Queue\\ShouldQueue;\n\nclass Ship implements ShouldQueue",
                    &["    use Retries;\n".to_string()],
                ),
            ),
        ]),
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        sorted(listed_unused(&output)),
        ["HasWidgets::widgetRows", "Retries::retryNote"]
    );
}

#[test]
fn unused_knows_installed_parents_traits_and_phps_interfaces() {
    let dir = unused_repo(
        "unused-hooks-first-party",
        &with_framework(vec![(
            "app/User.php",
            class(
                "use Illuminate\\Foundation\\Auth\\User as Authenticatable;\nuse Laravel\\Sanctum\\HasApiTokens;\n\nclass User extends Authenticatable implements \\JsonSerializable",
                &[
                    "    use HasApiTokens;\n".to_string(),
                    public("jsonSerialize"),
                    public("currentAccessToken"),
                    public("ownMethod"),
                ],
            ),
        )]),
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["User::ownMethod"]);
}

#[test]
fn unused_still_skips_a_class_with_a_parent_it_does_not_know() {
    let dir = unused_repo_of_methods(
        "unused-hooks-unknown",
        &[
            // A third-party package may call anything, so knowing `Model` is not enough.
            (
                "app/Post.php",
                class(
                    "use Illuminate\\Database\\Eloquent\\Model;\nuse Spatie\\MediaLibrary\\InteractsWithMedia;\n\nclass Post extends Model",
                    &[
                        "    use InteractsWithMedia;\n".to_string(),
                        public("searchShape"),
                    ],
                ),
            ),
            (
                "app/Invoice.php",
                class(
                    "use Laravel\\Nova\\Resource;\n\nclass Invoice extends Resource",
                    &[public("invoiceCards")],
                ),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), Vec::<String>::new());
}

#[test]
fn unused_follows_the_apps_own_base_classes_to_an_unread_parent() {
    // `neverAsked` and `total` are written, but nothing reads them.
    let words = "<?php\n$q->recent()->hidden()->body(); Post::onSale(); $post->payment_label; $room->tidy();\n$neverAsked = $total;\n".to_string();
    let model = "use Illuminate\\Database\\Eloquent\\Model;";
    let child =
        |file: &'static str, header: &str, members: &[String]| (file, class(header, members));
    let dir = unused_repo_of_methods(
        "unused-app-base",
        &[
            child(
                "app/Models/Root.php",
                &format!("namespace App\\Models;\n\n{model}\n\nabstract class Root extends Model"),
                &[],
            ),
            child(
                "app/Models/Base.php",
                "namespace App\\Models;\n\nabstract class Base extends Root",
                &[],
            ),
            child(
                "app/Models/Post.php",
                "namespace App\\Models;\n\nclass Post extends Base",
                &[
                    public("scopeRecent"),
                    public("scopeOnSale"),
                    public("getPaymentLabelAttribute"),
                    // Nothing writes `neverAsked`, so this is dead under the app's own base.
                    public("scopeNeverAsked"),
                    // `->tidy` is the call to the method of that name below.
                    public("scopeTidy"),
                    method("private function scopeHidden()"),
                ],
            ),
            // Its own `Base`, which builds on nothing.
            child(
                "app/Reports/Base.php",
                "namespace App\\Reports;\n\nabstract class Base",
                &[],
            ),
            child(
                "app/Reports/Sales.php",
                "namespace App\\Other;\n\nuse App\\Reports\\Base;\n\nclass Sales extends Base",
                &[public("salesTotal")],
            ),
            // Only `extends` passes this on: a trait's and an interface's parents do not.
            child(
                "app/Logs.php",
                "trait Logs",
                &["    use Vendor\\Package\\Writes;\n".to_string()],
            ),
            child(
                "app/Sends.php",
                "interface Sends extends \\Vendor\\Package\\Sender",
                &[],
            ),
            child(
                "app/Plain.php",
                "class Plain implements Sends",
                &["    use Logs;\n".to_string()],
            ),
            child(
                "app/Note.php",
                "class Note extends Plain",
                &[public("noteBody")],
            ),
            child(
                "app/First.php",
                "class First extends Second",
                &[public("goRound")],
            ),
            child("app/Second.php", "class Second extends First", &[]),
            child("app/Room.php", "class Room", &[public("tidy")]),
            ("app/words.php", words),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        sorted(listed_unused(&output)),
        [
            "First::goRound",
            "Note::noteBody",
            "Post::scopeHidden",
            "Post::scopeNeverAsked",
            "Post::scopeTidy",
            "Sales::salesTotal"
        ]
    );
}

#[test]
fn unused_leaves_alone_methods_named_after_a_trait_it_cannot_read() {
    let send = "use Vendor\\Auth\\SendsEmails;";
    let dir = unused_repo_of_methods(
        "unused-trait-unread",
        &[
            ("app/Controller.php", class("class Controller", &[])),
            (
                "app/Forgot.php",
                class(
                    &format!("{send}\n\nclass Forgot extends Controller"),
                    &[
                        "    use SendsEmails;\n".to_string(),
                        public("sendFailed"),
                        method("private function sendNever()"),
                        // Nothing in the trait's name is about totals.
                        public("monthlyTotal"),
                    ],
                ),
            ),
            // The app's own trait puts the unread one into its users.
            (
                "app/Mails.php",
                class(
                    &format!("{send}\n\ntrait Mails"),
                    &["    use SendsEmails;\n".to_string()],
                ),
            ),
            (
                "app/Invite.php",
                class(
                    "class Invite",
                    &["    use Mails;\n".to_string(), public("emailInvite")],
                ),
            ),
            // A parent's trait says nothing about the methods of its subclasses.
            (
                "app/Base.php",
                class(
                    &format!("{send}\n\nclass Base"),
                    &["    use SendsEmails;\n".to_string()],
                ),
            ),
            (
                "app/Report.php",
                class("class Report extends Base", &[public("sendReport")]),
            ),
            // An installed trait says what it calls.
            (
                "app/Order.php",
                class(
                    "use Vendor\\Audit\\Sends;\n\nclass Order",
                    &["    use Sends;\n".to_string(), public("sendOrder")],
                ),
            ),
            (
                "vendor/vendor/audit/Sends.php",
                class("namespace Vendor\\Audit;\n\ntrait Sends", &[]),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        sorted(listed_unused(&output)),
        [
            "Forgot::monthlyTotal",
            "Forgot::sendNever",
            "Order::sendOrder",
            "Report::sendReport"
        ]
    );
}

#[test]
fn unused_reads_a_repository_that_declares_a_framework_type_as_its_own() {
    let dir = unused_repo_of_methods(
        "unused-hooks-own",
        &[
            (
                "src/Command.php",
                class("namespace Illuminate\\Console;\n\nclass Command", &[]),
            ),
            (
                "src/Sync.php",
                class(
                    "use Illuminate\\Console\\Command;\n\nclass Sync extends Command",
                    &[public("interact")],
                ),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["Sync::interact"]);
}

#[test]
fn unused_leaves_alone_hooks_called_under_a_built_name() {
    let dir = unused_repo_of_methods(
        "unused-hooks-built",
        &with_framework(vec![
            // Livewire puts the trait's own name on the end of the hook's.
            (
                "app/SendsMail.php",
                class(
                    "trait SendsMail",
                    &[
                        public("hydrateSendsMail"),
                        public("queryStringSendsMail"),
                        public("hydrateSomethingElse"),
                    ],
                ),
            ),
            (
                "app/Inbox.php",
                class(
                    "use Livewire\\Component;\n\nclass Inbox extends Component",
                    &["    use SendsMail;\n".to_string()],
                ),
            ),
            // Not an observer, so nothing calls a method for being named after a model event.
            ("app/Bin.php", class("class Bin", &[public("restoring")])),
            (
                "app/StripeController.php",
                class(
                    "use Laravel\\Cashier\\Http\\Controllers\\WebhookController;\n\nclass StripeController extends WebhookController",
                    &[
                        method("protected function handleCheckoutSessionCompleted()"),
                        method("protected function handleNeverSent()"),
                        method("protected function lineItems()"),
                    ],
                ),
            ),
            (
                "config/stripe.php",
                "<?php\n\nreturn ['checkout_session_completed'];\n".to_string(),
            ),
        ]),
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        sorted(listed_unused(&output)),
        [
            "Bin::restoring",
            "SendsMail::hydrateSomethingElse",
            "StripeController::handleNeverSent",
            "StripeController::lineItems"
        ]
    );
}

#[test]
fn unused_sees_hooks_past_a_trait_a_second_package_folder_and_a_shared_name() {
    let dir = unused_repo_of_methods(
        "unused-hooks-reach",
        &with_framework(vec![
            // Livewire's property hooks, in a trait that only a component uses.
            (
                "app/Uploads.php",
                class(
                    "trait Uploads",
                    &[public("updatedFormUploads"), public("uploadRows")],
                ),
            ),
            (
                "app/Editor.php",
                class(
                    "use Livewire\\Component;\n\nclass Editor extends Component",
                    &["    use Uploads;\n".to_string()],
                ),
            ),
            (
                "config/forms.php",
                "<?php\n\nreturn ['form_uploads'];\n".to_string(),
            ),
            // A trait from the dependency's second folder.
            (
                "app/Register.php",
                class(
                    "use Illuminate\\Foundation\\Auth\\RegistersUsers;\n\nclass Register",
                    &[
                        "    use RegistersUsers;\n".to_string(),
                        public("showRegistrationForm"),
                    ],
                ),
            ),
            // The app's `Parser` is not the one its parent is built on.
            (
                "app/Modern.php",
                class(
                    "namespace App;\n\nuse Vendor\\Pdf\\Parser;\n\nclass Modern extends Parser",
                    &[public("crossReference")],
                ),
            ),
            (
                "app/Compat/Parser.php",
                class("namespace App\\Compat;\n\nclass Parser", &[]),
            ),
            // Written from inside the namespace, so this parent is the repository's own.
            (
                "app/Generated/Row.php",
                class("namespace App\\Generated;\n\nclass Row", &[]),
            ),
            (
                "app/Order.php",
                class(
                    "namespace App;\n\nclass Order extends Generated\\Row",
                    &[public("orderTotal")],
                ),
            ),
        ]),
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        sorted(listed_unused(&output)),
        ["Order::orderTotal", "Uploads::uploadRows"]
    );
}

#[test]
fn unused_reads_a_name_built_around_a_word_the_code_writes() {
    let dir = unused_repo_of_methods(
        "unused-hooks-around",
        &with_framework(vec![
            // Backpack builds `getSMSForm` out of the operation's name.
            (
                "app/SMSOperation.php",
                class(
                    "use Backpack\\CRUD\\HasForm;\n\ntrait SMSOperation",
                    &[
                        "    use HasForm;\n".to_string(),
                        public("getSMSForm"),
                        public("postSMSForm"),
                        public("getFaxForm"),
                        // Three letters at one end of a name are too little to go on.
                        public("resendSMS"),
                    ],
                ),
            ),
            (
                "app/Sms.php",
                class("class Sms", &["    use SMSOperation;\n".to_string()]),
            ),
            (
                "app/routes.php",
                "<?php\n\n$operation = 'SMS';\n".to_string(),
            ),
        ]),
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        sorted(listed_unused(&output)),
        ["SMSOperation::getFaxForm", "SMSOperation::resendSMS"]
    );
}

#[test]
fn unused_words_code_outside_callers_may_use() {
    let dir = unused_repo(
        "unused-outside",
        &[
            (
                "composer.json",
                "{\n    \"type\": \"library\"\n}\n".to_string(),
            ),
            (
                "lib/public/Api.php",
                class("class Api", &[public("publicEntry")]),
            ),
            (
                "modules/Pdf/Hook.php",
                class("class Hook", &[public("renderPdf")]),
            ),
            ("src/Inner.php", class("class Inner", &[public("tidyUp")])),
            ("classes.txt", "Api Hook Inner\n".to_string()),
        ],
    );
    let out = text(&run_in(&["unused"], &dir));
    std::fs::remove_dir_all(dir).unwrap();
    assert!(
        out.contains("This is a library, so outside code may call any of these."),
        "{out}"
    );
    assert!(
        out.contains("Api::publicEntry (may be called from outside)\n"),
        "{out}"
    );
    assert!(
        out.contains("Hook::renderPdf (may be called from outside)\n"),
        "{out}"
    );
    assert!(out.contains("Inner::tidyUp\n"), "{out}");
    assert!(!out.contains("safe to delete"), "{out}");
}

#[test]
fn unused_takes_a_named_package_with_no_type_for_a_library() {
    let cases = [
        ("named", "{\"name\": \"acme/kit\"}", true),
        ("unnamed", "{\"require\": {}}", false),
        (
            "project",
            "{\"name\": \"acme/app\", \"type\": \"project\"}",
            false,
        ),
    ];
    for (case, manifest, library) in cases {
        let dir = unused_repo(
            &format!("unused-untyped-{case}"),
            &[
                ("composer.json", manifest.to_string()),
                ("src/Inner.php", class("class Inner", &[public("tidyUp")])),
                ("classes.txt", "Inner\n".to_string()),
            ],
        );
        let out = text(&run_in(&["unused"], &dir));
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            out.contains("This is a library, so outside code may call any of these."),
            library,
            "{case}: {out}"
        );
    }
}

#[test]
fn unused_under_a_folder_still_reads_the_whole_repository() {
    let dir = unused_repo(
        "unused-folder",
        &[
            (
                "app/Order.php",
                class("class Order", &[public("routedTo"), public("forgotten")]),
            ),
            (
                "routes/web.php",
                "<?php\n\n$order->routedTo();\n\nfunction notUnderApp()\n{\n    return 1;\n}\n"
                    .to_string(),
            ),
        ],
    );
    let app = dir.join("app");
    let output = run_in(&["unused"], &app);
    let again = run_in(&["unused"], &app);
    let json: Value = serde_json::from_str(&text(&run_in(&["unused", "--json"], &app))).unwrap();
    let short = text(&run_in(&["unused", "--budget", "10"], &app));
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["Order::forgotten"]);
    assert_eq!(output.stdout, again.stdout);
    assert_eq!(json["items"][0]["path"], "Order.php");
    assert_eq!(json["items"][0]["name"], "Order::forgotten");
    assert!(short.contains("# omitted 1"), "{short}");
}

#[test]
fn unused_lists_classes_traits_interfaces_and_enums_nothing_refers_to() {
    let dir = unused_repo(
        "unused-classes",
        &[
            (
                "app/Dead.php",
                class("final class Dead", &[public("insideDead")]),
            ),
            ("app/Forgotten.php", class("trait Forgotten", &[])),
            ("app/Unmet.php", class("interface Unmet", &[])),
            ("app/Unpicked.php", class("enum Unpicked", &[])),
            (
                "app/Noted.php",
                "<?php\n\n// Noted\n/** @see Noted */\nclass Noted\n{\n}\n".to_string(),
            ),
            ("app/Built.php", class("class Built", &[public("spare")])),
            ("app/Mixed.php", class("trait Mixed_", &[])),
            ("app/Shape.php", class("interface Shape", &[])),
            ("app/Colour.php", class("enum Colour", &[])),
            (
                "app/run.php",
                "<?php\n\n$thing = new class {\n    use Mixed_;\n};\n\nfunction paint(Shape $shape)\n{\n    return [Colour::class, new Built, paint($shape)];\n}\n"
                    .to_string(),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    let root = dir.canonicalize().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        text(&output),
        format!(
            "# lyrebird {} unused {}: 6 classes and functions, ~23 lines that nothing in this repo refers to. Callers outside it are not checked.\n\
             app/Dead.php:3-9 class Dead\n\
             app/Built.php:5-8 Built::spare\n\
             app/Forgotten.php:3-5 trait Forgotten\n\
             app/Noted.php:5-7 class Noted\n\
             app/Unmet.php:3-5 interface Unmet\n\
             app/Unpicked.php:3-5 enum Unpicked\n",
            env!("CARGO_PKG_VERSION"),
            root.display()
        )
    );
}

#[test]
fn unused_leaves_alone_classes_a_framework_finds_by_itself() {
    let found = [
        ("database/migrations/a.php", "class AddColumn"),
        ("app/Listeners/b.php", "class SendReceipt"),
        ("tests/Unit/c.php", "class PriceTest"),
        ("app/Policies/d.php", "class OrderAccess"),
        ("app/e.php", "class InvoicePolicy"),
        ("app/f.php", "class Nightly extends Command"),
        ("app/g.php", "class Hourly extends BaseCommand"),
        (
            "app/h.php",
            "class Audits implements EventSubscriberInterface",
        ),
        ("app/i.php", "class Access extends Voter"),
        ("app/j.php", "#[AsController]\nclass Webhook"),
        ("_ide_helper_models.php", "class IdeHelperOrder"),
        ("app/k.php", "class AlertBox"),
        ("app/l.php", "class UserProfile"),
        ("app/m.php", "class Migrate extends MigrateCommand"),
    ];
    let mut files: Vec<(&str, String)> = found
        .iter()
        .map(|(path, header)| (*path, class(header, &[])))
        .collect();
    files.extend([
        (
            "app/Base.php",
            class("class BaseCommand extends Command", &[]),
        ),
        // The application's own `Command` must not hide the dependency's.
        (
            "app/Models/Command.php",
            class("class Command extends Model", &[]),
        ),
        (
            "app/Routed.php",
            class(
                "class Routed",
                &[method("#[Route('/a')]\n    public function show()")],
            ),
        ),
        (
            "resources/views/page.blade.php",
            "<x-alert-box /> <livewire:user-profile />\n".to_string(),
        ),
        // Controls: parents that are installed and found nothing by themselves.
        (
            "vendor/acme/lib/src/JsonResource.php",
            class("namespace Acme;\n\nclass JsonResource", &[]),
        ),
        (
            "vendor/acme/lib/src/ServiceProvider.php",
            class("namespace Acme;\n\nclass ServiceProvider", &[]),
        ),
        (
            "app/OrderResource.php",
            class(
                "use Acme\\JsonResource;\n\nclass OrderResource extends JsonResource",
                &[],
            ),
        ),
        (
            "app/MailProvider.php",
            class(
                "use Acme\\ServiceProvider;\n\nclass MailProvider extends ServiceProvider",
                &[],
            ),
        ),
    ]);
    let dir = unused_repo("unused-found", &files);
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        listed_unused(&output),
        ["class MailProvider", "class OrderResource"]
    );
}

#[test]
fn unused_leaves_alone_classes_in_a_folder_the_code_searches() {
    let searched = [
        "app/Values/Preferences/Theme.php",
        "app/Ai/Tools/Play.php",
        "app/Labels/Sheets/Avery.php",
        "app/Adapters/Jamf/JamfAdapter.php",
        "app/Importers/Csv.php",
        "app/Filament/Resources/Orders.php",
        "src/Widgets/Clock.php",
        "app/Maps/RowMap.php",
        "app/Http/Controllers/Auth/ResetPasswordController.php",
    ];
    let elsewhere = ["app/Other/Stray.php", "app/Logs/Keeper.php"];
    let mut files: Vec<(&str, String)> = searched
        .iter()
        .chain(&elsewhere)
        .map(|path| {
            let name = path.rsplit('/').next().unwrap().trim_end_matches(".php");
            (*path, class(&format!("class {name}"), &[]))
        })
        .collect();
    files.extend([
        (
            "app/Values/load.php",
            "<?php\n\nreturn glob(__DIR__ . '/Preferences/*.php');\n".to_string(),
        ),
        (
            "app/Agents/tools.php",
            "<?php\n\nreturn Finder::create()->files()->in(app_path('Ai/Tools'));\n".to_string(),
        ),
        (
            "app/Labels/all.php",
            "<?php\n\nreturn File::allFiles(__DIR__);\n".to_string(),
        ),
        (
            "app/adapters.php",
            "<?php\n\n$class = 'App\\\\Adapters\\\\'.$kind;\n".to_string(),
        ),
        (
            "app/importers.php",
            "<?php\n\n$class = \"App\\\\Importers\\\\{$kind}\";\n".to_string(),
        ),
        (
            "app/panel.php",
            "<?php\n\n$panel->discoverResources(in: app_path('Filament/Resources'));\n".to_string(),
        ),
        (
            "src/Support/widgets.php",
            "<?php\n\n$found = scandir(__DIR__.'/../Widgets');\n".to_string(),
        ),
        (
            "app/maps.php",
            "<?php\n\n$class = sprintf('App\\\\Maps\\%sMap', $type);\n".to_string(),
        ),
        ("routes/web.php", "<?php\n\nAuth::routes();\n".to_string()),
        // Controls: a root namespace, a file and a log pattern say nothing about these folders.
        (
            "app/Other/boot.php",
            "<?php\n\nrequire __DIR__.'/helpers.php';\n$class = 'App\\\\'.$name;\n$logs = glob(storage_path('logs/*.log'));\n"
                .to_string(),
        ),
    ]);
    let dir = unused_repo("unused-searched", &files);
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["class Keeper", "class Stray"]);
}

#[test]
fn unused_needs_a_git_repository() {
    let dir = temp_dir("unused-no-git");
    write(&dir, "a.php", "<?php\n");
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("git"));
}

#[test]
fn unused_leaves_alone_families_nothing_names() {
    // parent, children nothing names, children something names
    let families = [
        ("Handler", 5, 1),
        ("Report", 4, 0),
        ("Rule", 5, 2),
        ("Probe", 5, 0),
    ];
    let mut files = Vec::new();
    let mut named = String::new();
    for (parent, unnamed, others) in families {
        let link = if parent == "Probe" {
            "implements"
        } else {
            "extends"
        };
        files.push((
            format!("vendor/acme/lib/src/{parent}.php"),
            class(&format!("namespace Acme;\n\nclass {parent}"), &[]),
        ));
        for at in 0..unnamed + others {
            let name = format!("{parent}{at}");
            files.push((
                format!("app/{name}.php"),
                class(
                    &format!("use Acme\\{parent};\n\nclass {name} {link} {parent}"),
                    &[],
                ),
            ));
            if at >= unnamed {
                named += &format!("{name}\n");
            }
        }
    }
    files.push(("classes.txt".to_string(), named));
    let files: Vec<(&str, String)> = files
        .iter()
        .map(|(path, source)| (path.as_str(), source.clone()))
        .collect();
    let dir = unused_repo("unused-families", &files);
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    let mut listed = listed_unused(&output);
    listed.sort();
    let expected: Vec<String> = ["Report0", "Report1", "Report2", "Report3"]
        .iter()
        .chain(&["Rule0", "Rule1", "Rule2", "Rule3", "Rule4"])
        .map(|name| format!("class {name}"))
        .collect();
    assert_eq!(listed, expected);
}

fn acme_base(parent: &str) -> (&'static str, String) {
    (
        "vendor/acme/lib/src/Base.php",
        class(
            &format!("namespace Acme;\n\nclass Base{parent}"),
            &[public("render"), public("boot")],
        ),
    )
}

#[test]
fn unused_lists_what_an_installed_parent_does_not_declare() {
    let dir = unused_repo_of_methods(
        "unused-vendor-declared",
        &[
            acme_base(""),
            (
                "app/Widget.php",
                class(
                    "use Acme\\Base;\n\nclass Widget extends Base",
                    &[public("render"), public("helper")],
                ),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["Widget::helper"]);
}

#[test]
fn unused_reads_dependencies_from_the_vendor_dir_composer_names() {
    let (_, base) = acme_base("");
    let dir = unused_repo_of_methods(
        "unused-vendor-dir",
        &[
            (
                "composer.json",
                r#"{"config": {"vendor-dir": "./packages"}}"#.to_string(),
            ),
            ("packages/acme/lib/src/Base.php", base),
            (
                "app/Widget.php",
                class(
                    "use Acme\\Base;\n\nclass Widget extends Base",
                    &[public("render"), public("helper")],
                ),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["Widget::helper"]);
}

#[test]
fn a_vendor_dir_named_by_a_nested_composer_json_is_skipped() {
    let dir = temp_dir("nested-vendor-dir");
    for app in ["one", "two"] {
        let composer = dir.join(app).join("composer");
        std::fs::create_dir_all(composer.join("composer")).unwrap();
        write(
            &composer,
            "composer.json",
            r#"{"config": {"vendor-dir": "."}}"#,
        );
        write(&composer.join("composer"), "ClassLoader.php", LOADER);
        write(&dir.join(app), "App.php", LOADER);
    }
    let report = scan_dir(&dir, &[]);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(report["files"], 2, "only the two App.php: {report}");
}

#[test]
fn a_root_vendor_dir_of_dot_still_scans_the_project() {
    let dir = temp_dir("root-vendor-dir-dot");
    write(&dir, "composer.json", r#"{"config": {"vendor-dir": "."}}"#);
    write(&dir, "App.php", LOADER);
    let report = scan_dir(&dir, &[]);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(report["files"], 1, "{report}");
}

const LOADER: &str = "<?php\n\nfunction load($class) {\n    $path = str_replace('\\\\', '/', $class);\n    return $path;\n}\n";

#[test]
fn unused_skips_a_vendor_dir_a_nested_composer_json_names() {
    let dir = unused_repo_of_methods(
        "unused-nested-vendor-dir",
        &[
            (
                "apps/one/composer/composer.json",
                r#"{"config": {"vendor-dir": "."}}"#.to_string(),
            ),
            (
                "apps/one/composer/composer/Loader.php",
                class("class Loader", &[public("loaderSpare")]),
            ),
            (
                "apps/one/lib/Own.php",
                class("class Own", &[public("ownSpare")]),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["Own::ownSpare"]);
}

#[test]
fn unused_skips_everything_when_the_parent_is_not_installed() {
    let dir = unused_repo_of_methods(
        "unused-vendor-missing",
        &[(
            "app/Widget.php",
            class(
                "use Acme\\Base;\n\nclass Widget extends Base",
                &[public("render"), public("helper")],
            ),
        )],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), Vec::<String>::new());
}

#[test]
fn unused_skips_everything_when_a_grandparent_is_not_installed() {
    let dir = unused_repo_of_methods(
        "unused-vendor-grandparent",
        &[
            acme_base(" extends \\Elsewhere\\Root"),
            (
                "app/Widget.php",
                class(
                    "use Acme\\Base;\n\nclass Widget extends Base",
                    &[public("helper")],
                ),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), Vec::<String>::new());
}

fn calling_by_name(package: &str, namespace: &str, start: &str) -> (String, String) {
    (
        format!("vendor/{package}/src/Base.php"),
        class(
            &format!("namespace {namespace};\n\nclass Base"),
            &[method(&format!(
                "public function run($event)\n    {{\n        return $this->{{'{start}'.$event}}();\n    }}\n    public function noop()"
            ))],
        ),
    )
}

#[test]
fn unused_leaves_alone_a_name_an_installed_parents_package_builds() {
    let (path, contents) = calling_by_name("acme/lib", "Acme", "fire");
    let (other_path, other) = calling_by_name("other/pkg", "Other", "ping");
    let dir = unused_repo_of_methods(
        "unused-vendor-built",
        &[
            (&path, contents),
            (&other_path, other),
            (
                "app/Widget.php",
                class(
                    "use Acme\\Base;\n\nclass Widget extends Base",
                    &[
                        public("fireSaved"),
                        public("fireMissing"),
                        public("pingSaved"),
                        public("helper"),
                    ],
                ),
            ),
            ("docs/events.md", "Saved\n".to_string()),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        listed_unused(&output),
        ["Widget::fireMissing", "Widget::pingSaved", "Widget::helper"]
    );
}

#[test]
fn unused_reads_a_parent_written_without_its_namespace_in_a_dependency() {
    let dir = unused_repo_of_methods(
        "unused-vendor-same-namespace",
        &[
            acme_base(" extends Root"),
            (
                "vendor/acme/lib/src/Root.php",
                class("namespace Acme;\n\nclass Root", &[public("grow")]),
            ),
            (
                "app/Widget.php",
                class(
                    "use Acme\\Base;\n\nclass Widget extends Base",
                    &[public("grow"), public("helper")],
                ),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["Widget::helper"]);
}

#[test]
fn unused_follows_dependencies_wherever_their_packages_lead() {
    let (built_path, built) = calling_by_name("other/pkg", "Other\\Support", "ping");
    let dir = unused_repo_of_methods(
        "unused-vendor-chain",
        &[
            // The parent is in another package, in a file not named after it.
            acme_base(" extends \\Other\\Root"),
            (
                "vendor/other/pkg/src/all.php",
                class(
                    "namespace Other;\n\nCLASS /* the root */ Root extends Support\\Base",
                    &[public("grow")],
                ),
            ),
            (&built_path, built),
            (
                "vendor/stranger/pkg/src/Loader.php",
                class(
                    "namespace Stranger;\n\nclass Loader",
                    &[method(
                        "public function load($container)\n    {\n        $container->registerForAutoconfiguration(\\Acme\\Base::class);\n    }\n    public function noop()",
                    )],
                ),
            ),
            (
                "app/Widget.php",
                class(
                    "use Acme\\Base;\n\nclass Widget extends Base",
                    &[public("grow"), public("pingSaved"), public("helper")],
                ),
            ),
            ("docs/events.md", "Saved\n".to_string()),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["Widget::helper"]);
}

#[test]
fn unused_leaves_alone_classes_whose_ancestor_somebody_looks_for() {
    let dir = unused_repo(
        "unused-registered",
        &[
            (
                "vendor/acme/lib/src/Plugin.php",
                class("namespace Acme;\n\ninterface Plugin", &[]),
            ),
            (
                "vendor/acme/lib/src/Loader.php",
                class(
                    "namespace Acme;\n\nclass Loader",
                    &[method(
                        "public function load($container)\n    {\n        $container->registerForAutoconfiguration(Plugin::class);\n    }\n    public function noop()",
                    )],
                ),
            ),
            (
                "app/Billing.php",
                class("use Acme\\Plugin;\n\nclass Billing implements Plugin", &[]),
            ),
            ("app/Handler.php", class("interface Handler", &[])),
            (
                "app/Email.php",
                class("class Email implements Handler", &[]),
            ),
            (
                "app/Kernel.php",
                class(
                    "class Kernel",
                    &[method(
                        "public function boot($container, $e)\n    {\n        $container->registerForAutoconfiguration(Handler::class);\n        return is_subclass_of($e, \\Throwable::class);\n    }\n    public function noop()",
                    )],
                ),
            ),
            (
                "app/run.php",
                "<?php\n\n(new Kernel)->boot(1, 2);\n(new Kernel)->noop();\n$handler = Handler::class;\n".to_string(),
            ),
            ("app/Orphan.php", class("class Orphan", &[])),
            ("app/Broken.php", class("class Broken extends \\Exception", &[])),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["class Broken", "class Orphan"]);
}

#[test]
fn unused_leaves_alone_classes_built_on_a_parent_with_an_attribute() {
    let dir = unused_repo(
        "unused-attributed-parent",
        &[
            (
                "app/Source.php",
                "<?php\n\n#[AutoconfigureTag('app.source')]\ninterface Source\n{\n}\n".to_string(),
            ),
            ("app/Feed.php", class("class Feed implements Source", &[])),
            ("app/Orphan.php", class("class Orphan", &[])),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["class Orphan"]);
}

#[test]
fn unused_leaves_alone_a_name_an_installed_parent_asks_for_by_name() {
    let dir = unused_repo_of_methods(
        "unused-vendor-asked-for",
        &[
            (
                "vendor/acme/lib/src/Base.php",
                class(
                    "namespace Acme;\n\nclass Base",
                    &[method(
                        "public function run()\n    {\n        if (method_exists($this, 'afterSave')) {\n            $this->afterSave();\n        }\n        return [$this, 'afterLoad'];\n    }\n    public function noop()",
                    )],
                ),
            ),
            (
                "vendor/other/pkg/Other.php",
                class(
                    "namespace Other;\n\nclass Other",
                    &[method(
                        "public function run()\n    {\n        return is_callable([$this, 'afterOther']);\n    }\n    public function noop()",
                    )],
                ),
            ),
            (
                "app/Widget.php",
                class(
                    "use Acme\\Base;\n\nclass Widget extends Base",
                    &[
                        public("afterSave"),
                        public("afterLoad"),
                        public("afterOther"),
                        public("afterNothing"),
                    ],
                ),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        listed_unused(&output),
        ["Widget::afterOther", "Widget::afterNothing"]
    );
}

#[test]
fn unused_leaves_alone_a_class_an_installed_parents_package_names_by_its_ending() {
    let dir = unused_repo(
        "unused-vendor-ending",
        &[
            (
                "vendor/acme/lib/src/Wrapper.php",
                class(
                    "namespace Acme;\n\nclass Wrapper",
                    &[method(
                        "public static function of($model)\n    {\n        return $model . 'Proxy';\n    }\n    public function noop()",
                    )],
                ),
            ),
            (
                "vendor/other/pkg/Other.php",
                class(
                    "namespace Other;\n\nclass Other",
                    &[method(
                        "public static function of($model)\n    {\n        return $model . 'Probe';\n    }\n    public function noop()",
                    )],
                ),
            ),
            (
                "app/OrderProxy.php",
                class(
                    "use Acme\\Wrapper;\n\nclass OrderProxy extends Wrapper",
                    &[],
                ),
            ),
            (
                "app/RefundProxy.php",
                class(
                    "use Acme\\Wrapper;\n\nclass RefundProxy extends Wrapper",
                    &[],
                ),
            ),
            (
                "app/OrderProbe.php",
                class(
                    "use Acme\\Wrapper;\n\nclass OrderProbe extends Wrapper",
                    &[],
                ),
            ),
            ("docs/models.md", "Order\n".to_string()),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        listed_unused(&output),
        ["class OrderProbe", "class RefundProxy"]
    );
}

#[test]
fn unused_reads_the_method_an_event_in_config_names() {
    let dir = unused_repo_of_methods(
        "unused-event-config",
        &[
            (
                "app/Listener.php",
                class(
                    "class Listener",
                    &[
                        public("onKernelControllerArguments"),
                        public("onKernelNeverFired"),
                    ],
                ),
            ),
            (
                "config/services.yaml",
                "services:\n    App\\Listener:\n        tags:\n            - { name: kernel.event_listener, event: kernel.controller_arguments }\n"
                    .to_string(),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["Listener::onKernelNeverFired"]);
}

#[test]
fn unused_leaves_alone_a_traits_methods_when_its_users_parents_are_not_installed() {
    let dir = unused_repo_of_methods(
        "unused-trait-unreadable",
        &[
            (
                "app/Presenter.php",
                class("trait Presenter", &[public("getRolesAttribute")]),
            ),
            (
                "app/User.php",
                class(
                    "use Illuminate\\Database\\Eloquent\\Model;\n\nclass User extends Model",
                    &["    use Presenter;\n".to_string()],
                ),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), Vec::<String>::new());
}

#[test]
fn unused_reads_a_trait_private_method_the_installed_trait_calls() {
    let dir = unused_repo_of_methods(
        "unused-vendor-trait-private",
        &[
            (
                "vendor/acme/lib/src/Boots.php",
                class(
                    "namespace Acme;\n\ntrait Boots",
                    &[method(
                        "private function allowed()\n    {\n        return 1;\n    }\n    public function check()\n    {\n        return $this->allowed();\n    }\n    public function noop()",
                    )],
                ),
            ),
            (
                "app/Kernel.php",
                class(
                    "use Acme\\Boots;\n\nclass Kernel",
                    &[
                        "    use Boots;\n".to_string(),
                        method("private function allowed()"),
                        method("private function forgotten()"),
                    ],
                ),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["Kernel::forgotten"]);
}

#[test]
fn unused_leaves_alone_a_method_whose_docblock_names_an_annotation() {
    let dir = unused_repo_of_methods(
        "unused-annotated-method",
        &[(
            "app/Meta.php",
            class(
                "class Meta",
                &[
                    method(
                        "/**\n     * @ORM\\PrePersist\n     */\n    public function serialise()",
                    ),
                    method("/**\n     * @return string\n     */\n    public function plain()"),
                ],
            ),
        )],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["Meta::plain"]);
}

#[test]
fn unused_reads_a_lowercase_name_built_from_a_start() {
    let dir = unused_repo_of_methods(
        "unused-lowercase-action",
        &[
            (
                "vendor/acme/lib/src/Controller.php",
                class(
                    "namespace Acme;\n\nclass Controller",
                    &[method(
                        "public function run($id)\n    {\n        return method_exists($this, 'action'.$id);\n    }\n    public function noop()",
                    )],
                ),
            ),
            (
                "app/Optin.php",
                class(
                    "use Acme\\Controller;\n\nclass Optin extends Controller",
                    &[public("actionaddtokens"), public("actionnever")],
                ),
            ),
            ("docs/urls.md", "optin/addtokens\n".to_string()),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["Optin::actionnever"]);
}

#[test]
fn unused_reads_a_function_named_by_a_built_ending() {
    let dir = unused_repo(
        "unused-function-ending",
        &[
            (
                "plugins/piwik.php",
                "<?php\n\nfunction piwik_init($conf)\n{\n    return 1;\n}\n\nfunction piwik_helper($conf)\n{\n    return 2;\n}\n"
                    .to_string(),
            ),
            (
                "app/Plugins.php",
                class(
                    "class Plugins",
                    &[method(
                        "public function load($name, $conf)\n    {\n        $init = $name . '_init';\n        return function_exists($init) ? $init($conf) : null;\n    }\n    public function noop()",
                    )],
                ),
            ),
            ("app/run.php", "<?php\n\n(new Plugins)->load('piwik', 1);\n(new Plugins)->noop();\n".to_string()),
            ("config/plugins.txt", "piwik\n".to_string()),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["piwik_helper"]);
}

#[test]
fn unused_leaves_alone_a_getter_a_template_reads_as_a_property() {
    let dir = unused_repo_of_methods(
        "unused-template-property",
        &[
            (
                "src/Cart.php",
                class(
                    "class Cart",
                    &[
                        public("getItemCount"),
                        public("isEmpty"),
                        public("hasCoupon"),
                        public("getSecret"),
                    ],
                ),
            ),
            (
                "templates/cart.html.twig",
                "{{ cart.itemCount }} {% if cart.empty %}{{ cart.hasCoupon }}{% endif %}"
                    .to_string(),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(listed_unused(&output), ["Cart::getSecret"]);
}

fn priced(name: &str, thing: &str) -> String {
    format!(
        "    public function {name}(${thing})\n    {{\n        $weight = ${thing}->getWeight();\n        $base = $weight * 2;\n        if ($base < 10) {{\n            $base = 10;\n        }}\n        $fee = ${thing}->zone() * 3;\n        $total = $base + $fee;\n        return round($total, 2);\n    }}\n"
    )
}

/// Two classes whose methods are copies of each other. `callers` is the code that uses them.
fn copies_repo(name: &str, callers: &str) -> std::path::PathBuf {
    unused_repo_of_methods(
        name,
        &[
            (
                "app/Parcel.php",
                class("class Parcel", &[priced("priceFor", "parcel")]),
            ),
            (
                "app/Crate.php",
                class("class Crate", &[priced("costOf", "crate")]),
            ),
            ("app/run.php", format!("<?php\n\n{callers}\n")),
        ],
    )
}

#[test]
fn scan_says_to_delete_a_copy_nothing_refers_to() {
    let dir = copies_repo("scan-delete-some", "(new Parcel)->priceFor($p);");
    let plain = text(&run_in(&["scan"], &dir));
    let json: Value = serde_json::from_slice(&run_in(&["scan", "--json"], &dir).stdout).unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let block: Vec<&str> = plain.lines().skip(1).take(4).collect();
    assert_eq!(
        block[1..],
        [
            "  nothing in this repo refers to 1 of 2: delete those, don't merge",
            "  app/Crate.php:5-15 costOf (unused)",
            "  app/Parcel.php:5-15 priceFor",
        ],
        "{plain}"
    );
    let members = json["groups"][0]["members"].as_array().unwrap();
    assert_eq!(members[0]["unused"], true, "{json}");
    assert!(members[1].get("unused").is_none(), "{json}");
}

#[test]
fn scan_says_to_delete_when_every_copy_is_unused() {
    let dir = copies_repo("scan-delete-all", "");
    let plain = text(&run_in(&["scan"], &dir));
    std::fs::remove_dir_all(dir).unwrap();
    assert!(
        plain.contains("  nothing in this repo refers to any copy: delete, don't merge\n"),
        "{plain}"
    );
    assert_eq!(plain.matches("(unused)").count(), 2, "{plain}");
}

#[test]
fn scan_adds_nothing_when_every_copy_is_used() {
    let dir = copies_repo(
        "scan-delete-none",
        "(new Parcel)->priceFor($p);\n(new Crate)->costOf($c);",
    );
    let plain = text(&run_in(&["scan"], &dir));
    let json = text(&run_in(&["scan", "--json"], &dir));
    std::fs::remove_dir_all(dir).unwrap();
    assert!(plain.contains(" functions x2"), "{plain}");
    assert!(!plain.contains("unused"), "{plain}");
    assert!(!json.contains("unused"), "{json}");
}

fn copies_of_priced(name: &str, classes: &[&str], callers: &str) -> std::path::PathBuf {
    let mut files: Vec<(String, String)> = classes
        .iter()
        .map(|name| {
            let method = priced(&format!("{}Cost", name.to_lowercase()), "item");
            (
                format!("app/{name}.php"),
                class(&format!("class {name}"), &[method]),
            )
        })
        .collect();
    files.push(("app/run.php".to_string(), format!("<?php\n\n{callers}\n")));
    let files: Vec<(&str, String)> = files.iter().map(|(f, c)| (f.as_str(), c.clone())).collect();
    unused_repo_of_methods(name, &files)
}

#[test]
fn unused_copies_are_priced_as_deletion() {
    const USED: &str = "(new Parcel)->parcelCost($p);";
    let cases: [(&str, &[&str], &str, u64); 3] = [
        ("all-unused", &["Crate", "Parcel"], "", 22),
        ("one-left", &["Crate", "Parcel"], USED, 11),
        (
            "two-left",
            &["Crate", "Pallet", "Parcel"],
            "(new Parcel)->parcelCost($p);\n(new Pallet)->palletCost($p);",
            22,
        ),
    ];
    for (name, classes, callers, removable) in cases {
        let dir = copies_of_priced(&format!("price-{name}"), classes, callers);
        let report = scan_dir(&dir, &[]);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            report["groups"][0]["removable"], removable,
            "{name}: {report}"
        );
    }
}

#[test]
fn unmarked_copies_keep_the_merge_price() {
    let library = r#"{"name": "acme/parcels"}"#;
    for (name, manifest, extra) in [
        ("no-unused", None, &["--no-unused"][..]),
        ("library", Some(library), &[][..]),
    ] {
        let dir = copies_of_priced(&format!("price-{name}"), &["Crate", "Parcel"], "");
        if let Some(manifest) = manifest {
            write(&dir, "composer.json", manifest);
            git(&dir, &["add", "-A"]);
        }
        let report = scan_dir(&dir, extra);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(report["groups"][0]["removable"], 11, "{name}: {report}");
    }
}

#[test]
fn deleting_ranks_above_a_bigger_merge() {
    let tallied = |name: &str| {
        let steps: String = (1..=11)
            .map(|step| format!("        $rows[] = $rows[{step}] . 'x';\n"))
            .collect();
        format!("    public function {name}($rows)\n    {{\n{steps}        return $rows;\n    }}\n")
    };
    let dir = unused_repo_of_methods(
        "price-rank",
        &[
            (
                "app/Parcel.php",
                class("class Parcel", &[priced("priceFor", "parcel")]),
            ),
            (
                "app/Crate.php",
                class("class Crate", &[priced("costOf", "crate")]),
            ),
            ("app/Ledger.php", class("class Ledger", &[tallied("tally")])),
            (
                "app/Journal.php",
                class("class Journal", &[tallied("count")]),
            ),
            (
                "app/run.php",
                "<?php\n\n(new Ledger)->tally($r);\n(new Journal)->count($r);\n".to_string(),
            ),
        ],
    );
    let plain = text(&run_in(&["scan"], &dir));
    let found = entries(&plain);
    let top = found[0].split([' ', ']']).nth(1).unwrap();
    assert!(dismiss(&dir, &[top]).status.success());
    let after = entries(&scan_text(&dir, &[]));
    std::fs::remove_dir_all(dir).unwrap();
    assert!(plain.lines().next().unwrap().contains("~37 "), "{plain}");
    assert!(
        found[0].starts_with("[1 ") && found[0].contains("~22 removable"),
        "{plain}"
    );
    assert!(
        found[1].starts_with("[2 ")
            && found[1].contains(" functions x2, 15 lines each, ~15 removable"),
        "{plain}"
    );
    assert_eq!(after, found[1..]);
}

#[test]
fn scan_works_outside_a_git_repository() {
    let dir = temp_dir("scan-delete-no-git");
    write(
        &dir,
        "Parcel.php",
        &class("class Parcel", &[priced("priceFor", "parcel")]),
    );
    write(
        &dir,
        "Crate.php",
        &class("class Crate", &[priced("costOf", "crate")]),
    );
    let output = run_in(&["scan"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(text(&output).contains(" functions x2"));
    assert!(!text(&output).contains("unused"));
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[test]
fn scan_no_unused_skips_the_check() {
    let dir = copies_repo("scan-delete-opt-out", "(new Parcel)->priceFor($p);");
    let plain = text(&run_in(&["scan", "--no-unused"], &dir));
    let json = text(&run_in(&["scan", "--no-unused", "--json"], &dir));
    std::fs::remove_dir_all(dir).unwrap();
    assert!(plain.contains(" functions x2"), "{plain}");
    assert!(!plain.contains("unused"), "{plain}");
    assert!(!json.contains("unused"), "{json}");
}

const PASSAGE: [&str; 4] = [
    "function collectUnique(items, limit) {\n  const kept = [];\n  const seen = new Set();\n  for (const item of items) {\n    const key = item.groupId + ':' + item.label;\n    if (seen.has(key) || kept.length >= limit) {\n      continue;\n    }\n    seen.add(key);\n    kept.push({ key, total: item.count * 2 });\n  }\n  return kept.sort((a, b) => a.total - b.total);\n}\n",
    "function averageBy(rows, field) {\n  let sum = 0;\n  let counted = 0;\n  for (const row of rows) {\n    const value = Number(row[field]);\n    if (Number.isNaN(value)) {\n      continue;\n    }\n    sum += value;\n    counted += 1;\n  }\n  if (counted === 0) {\n    return null;\n  }\n  return Math.round((sum / counted) * 100) / 100;\n}\n",
    "function describeRange(low, high, unit) {\n  const parts = [];\n  if (low !== undefined) {\n    parts.push('from ' + low + ' ' + unit);\n  }\n  if (high !== undefined) {\n    parts.push('up to ' + high + ' ' + unit);\n  }\n  const text = parts.join(' ');\n  return text.length > 0 ? text : 'any ' + unit;\n}\n",
    "function splitByWeek(entries) {\n  const weeks = new Map();\n  for (const entry of entries) {\n    const week = Math.floor(entry.day / 7);\n    const bucket = weeks.get(week) ?? [];\n    bucket.push(entry.name);\n    weeks.set(week, bucket);\n  }\n  return [...weeks.entries()].map(([week, names]) => ({ week, names }));\n}\n",
];

#[test]
fn copy_outside_a_longer_shared_passage_is_still_listed() {
    let dir = temp_dir("third-copy");
    write(&dir, "a.js", &PASSAGE.join("\n"));
    write(&dir, "b.js", &PASSAGE.join("\n"));
    write(&dir, "c.js", &PASSAGE[..2].join("\n"));
    let report: Value = serde_json::from_str(&text(&run_in(
        &["scan", "--json", "--level", "related"],
        &dir,
    )))
    .unwrap();
    let listed = groups_listing(&report, &["a.js", "b.js", "c.js"]);
    assert!(!listed.is_empty(), "{report:#}");
    std::fs::remove_dir_all(dir).unwrap();
}

const HEAD: &str = "        $order = $repo->find($id);
        $repo->lock($order, $id);
        $order->refresh(true);
        $logger->info('found', ['id' => $id]);
        $this->guard($order)->check();
        $events->dispatch(new Opened($order));
        $cache->forget('orders.' . $id);
        $metrics->count('orders', 1);
";

const MIDDLE: &str = "        if ($order->isLate()) {
            $order->penalise($id * 2);
            $mailer->warn($order->owner);
        }
";

const TAIL: &str = "        $lines = $order->lines()->sortBy('name');
        foreach ($lines as $line) {
            $line->price = $line->price * 1.2;
            $line->save();
        }
        $order->total = $lines->sum('price');
        $order->tax = $order->total / 5;
        $order->save();
        $mailer->send($order->owner, new Receipt($order));
        $audit->record($order->id, 'closed', $order->total);
        $cache->put('last', $order->id, 60);
        return $order->total;
";

/// Writes each body as the method `close` of `A.php`, `B.php` and so on, whose body starts on
/// line 7, and returns the group of those methods as JSON and as the text `scan --all` prints.
fn methods_group(name: &str, bodies: &[String]) -> (Value, String) {
    let dir = temp_dir(name);
    let paths: Vec<String> = ["A", "B", "C"][..bodies.len()]
        .iter()
        .zip(bodies)
        .map(|(class, body)| {
            let source = format!(
                "<?php\n\nclass {class}\n{{\n    public function close($repo, $id)\n    {{\n{body}    }}\n}}\n"
            );
            write(&dir, &format!("{class}.php"), &source);
            format!("{class}.php")
        })
        .collect();
    let report: Value = serde_json::from_slice(&run_in(&["scan", "--json"], &dir).stdout).unwrap();
    let out = text(&run_in(&["scan", "--all"], &dir));
    std::fs::remove_dir_all(dir).unwrap();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let found = groups_with(&report, "functions", &paths);
    assert_eq!(found.len(), 1, "{name}: {report}");
    (found[0].clone(), out)
}

#[test]
fn a_merge_counts_only_the_lines_the_copies_share() {
    let bodies = [[HEAD, TAIL].concat(), [HEAD, MIDDLE, TAIL].concat()];
    let (group, out) = methods_group("shared-middle", &bodies);
    // 8 and 12 shared lines, each costing 4 for the new function and a call in both copies.
    assert_eq!(group["removable"], 2 + 6, "{group}");
    assert_eq!(group["differs"], "same lines 7-14, 15-26 of the first copy");
    assert_eq!(out.matches("A.php:").count(), 1, "{out}");
    assert_eq!(
        out,
        methods_group("shared-middle-again", &bodies)
            .1
            .replace("-again", "")
    );
}

fn command_copy(items: &str, fallback: &str, ending: &str) -> String {
    format!(
        "{HEAD}        if ($repo->dev) {{
            $command = [$this->binary(), $tool, {items}];
        }}
        $result = array_merge($command ?? [{fallback}], $id);
{ending}"
    )
}

#[test]
fn an_extra_literal_list_item_is_passed_in_and_not_counted() {
    let bodies = [
        command_copy("'add'", "'tool', 'add'", "        return $result;\n"),
        command_copy(
            "'remove', '--dev'",
            "'tool', 'remove', '--dev'",
            "        return count($result);\n",
        ),
        command_copy("'add', '--dev'", "'tool', 'add'", "        return null;\n"),
    ];
    let (group, _) = methods_group("list-items", &bodies);
    // 12 shared lines in 3 copies: 36 - (12 for the new function, 4 around it, 3 calls); 3 values passed.
    assert_eq!(group["removable"], 17, "{group}");
    assert_eq!(group["differs"], "same lines 7-18 of the first copy");
}

#[test]
fn an_extra_literal_rule_line_stays_with_the_caller() {
    let rules = |extra: &str, ending: &str| {
        format!(
            "{HEAD}        $rules = [
            'name' => 'required|string',
{extra}            'email' => 'required|email',
        ];
        $repo->validate($rules, $id);
{ending}"
        )
    };
    let bodies = [
        rules("", "        $repo->done($id);\n"),
        rules(
            "            'phone' => 'nullable|string',\n",
            "        echo $id;\n",
        ),
    ];
    let (group, _) = methods_group("rule-lines", &bodies);
    // 13 lines each once the extra rule is left out: 26 - (13 + 6).
    assert_eq!(group["removable"], 7, "{group}");
    assert_eq!(group["differs"], "same lines 7-19 of the first copy");
}

#[test]
fn a_difference_that_is_not_a_literal_list_item_keeps_the_statement_out_of_the_run() {
    let cases = [
        (
            "extra-argument",
            "        $mailer->warn($order, $id);\n",
            "        $mailer->warn($order, $id, 'late');\n",
            "16-27",
            8,
        ),
        (
            "variable-item",
            "        $mailer->warn([$order]);\n",
            "        $mailer->warn([$order, $id]);\n",
            "16-27",
            8,
        ),
        (
            "longer-loop-body",
            "        foreach ($order->lines() as $line) {\n            $line->save();\n        }\n",
            "        foreach ($order->lines() as $line) {\n            $line->save();\n            $line->touch();\n        }\n",
            "18-29",
            8,
        ),
        ("extra-block", "", MIDDLE, "15-26", 8),
        (
            "too-many-values",
            "        $repo->set(['p' => $id], 'a', $id, 'b', $id, 'c', $id, 'd', $id);\n",
            "        $repo->set(['p' => $id, 'q' => 1], 'w', $id, 'x', $id, 'y', $id, 'z', $id);\n",
            "16-27",
            8,
        ),
    ];
    for (name, first, second, tail, removable) in cases {
        let bodies = [[HEAD, first, TAIL].concat(), [HEAD, second, TAIL].concat()];
        let (group, _) = methods_group(name, &bodies);
        assert_eq!(group["removable"], removable, "{name}: {group}");
        let expected = format!("same lines 7-14, {tail} of the first copy");
        assert_eq!(group["differs"], expected, "{name}: {group}");
    }
}

#[test]
fn an_addition_at_the_end_leaves_one_shared_run() {
    let tail = TAIL.replace("        return $order->total;\n", "");
    let bodies = [[HEAD, &tail].concat(), [HEAD, &tail, MIDDLE].concat()];
    let (group, _) = methods_group("shared-start", &bodies);
    assert_eq!(group["removable"], 19 - 6, "{group}");
    assert_eq!(group["differs"], "same lines 7-25 of the first copy");
}

#[test]
fn a_shared_run_that_returns_early_pays_for_checking_the_result() {
    let guard = "        if ($order === null) {\n            return null;\n        }\n";
    let tail = TAIL.replace("        return $order->total;\n", "");
    let bodies = [
        [HEAD, guard, &tail].concat(),
        [HEAD, guard, &tail, MIDDLE].concat(),
    ];
    let (group, _) = methods_group("shared-guard", &bodies);
    assert_eq!(group["removable"], 22 - (4 + 2 * 5), "{group}");
}

#[test]
fn copies_sharing_only_short_runs_save_nothing() {
    let pairs = [
        "        $repo->first($id, [$id, 'a'], $repo->next($id * 2), -$id);
        $repo->second($id . 'b', $repo->last($id), [$id => !$id]);
",
        "        $repo->third(isset($id), $id ?: 0, new Thing($id, [$id]));
        $repo->fourth($id[0], $id->size, (int) $id);
",
        "        $repo->fifth(fn($x) => $x + $id, $id++);
        $repo->sixth($id ? 'y' : 'n', count($id) > 1);
",
    ];
    let body = |own: &str| pairs.join(own);
    let bodies = [
        body("        unset($repo->cache);\n"),
        body("        echo $id;\n"),
    ];
    let (group, out) = methods_group("short-runs", &bodies);
    assert_eq!(group["removable"], 0, "{group}");
    assert_eq!(group["differs"], "structure differs");
    assert!(out.contains("structure differs"), "{out}");
}

#[test]
fn a_shared_run_needing_more_than_three_values_is_not_counted() {
    let changes = [
        ("'found'", "'seen'"),
        ("'orders.'", "'jobs.'"),
        ("'orders', 1", "'jobs', 1"),
        ("count('jobs', 1)", "count('jobs', 2)"),
    ];
    // Three values fit the new function's arguments, a fourth does not.
    for (changed, removable) in [(3, 2 + 6), (4, 6)] {
        let other = changes[..changed]
            .iter()
            .fold(HEAD.to_string(), |head, (from, to)| head.replace(from, to));
        let bodies = [[HEAD, TAIL].concat(), [&other, MIDDLE, TAIL].concat()];
        let (group, _) = methods_group(&format!("values-{changed}"), &bodies);
        assert_eq!(group["removable"], removable, "{changed}: {group}");
    }
    // One name changed in many places is one value.
    let other = HEAD.replace("$id", "$key");
    let bodies = [[HEAD, TAIL].concat(), [&other, MIDDLE, TAIL].concat()];
    let (group, _) = methods_group("values-repeated", &bodies);
    assert_eq!(group["removable"], 2 + 6, "{group}");
}

#[test]
fn a_shared_run_handing_back_two_values_is_not_counted() {
    let head = |writes: &str| {
        format!(
            "{writes}        $repo->lock($id);
        $logger->info('found', ['id' => $id]);
        $events->dispatch(new Opened($id));
        $cache->forget('orders.' . $id);
        $metrics->count('orders', 1);
        $queue->push(new Sync($id));
"
        )
    };
    let two = "        $first = $repo->find($id);\n        $second = $repo->owner($id);\n";
    for (name, writes, read, in_middle, removable) in [
        ("never-read", two, "$id", "$id", 2 + 6),
        ("one", two, "$first", "$id", 2 + 6),
        ("two", two, "$first, $second", "$id", 6),
        ("two-in-one-copy", two, "$first", "$second", 6),
        (
            "named-in-strings",
            two,
            "compact('first'), \"at $second\"",
            "$id",
            6,
        ),
        (
            "added-to",
            "        $first[] = $repo->find($id);\n        $second += $repo->owner($id);\n",
            "$first, $second",
            "$id",
            6,
        ),
        (
            "unpacked",
            "        [$first, $second] = $repo->pair($id);\n        $repo->touch($id);\n",
            "$first, $second",
            "$id",
            6,
        ),
        (
            "properties",
            "        $repo->first = $repo->find($id);\n        $repo->second = $repo->owner($id);\n",
            "$repo->first, $repo->second",
            "$id",
            2 + 6,
        ),
    ] {
        let tail = format!("        $audit->note({read});\n{TAIL}").replace("$order", "$repo");
        let tail = tail.replace("        $cache->put('last', $repo->id, 60);\n", "");
        let middle =
            format!("        if ($id) {{\n            $mailer->warn({in_middle});\n        }}\n");
        let head = head(writes);
        let bodies = [[&*head, &tail].concat(), [&*head, &middle, &tail].concat()];
        let (group, _) = methods_group(&format!("hand-back-{name}"), &bodies);
        assert_eq!(group["removable"], removable, "{name}: {group}");
    }
}

#[test]
fn a_shared_run_declaring_two_constants_read_later_is_not_counted() {
    let head = "  const first = repo.find(id);
  const second = repo.owner(id);
  repo.lock(id, true);
  logger.info('found', { id: id });
  events.dispatch(new Opened(id));
  cache.forget('orders.' + id);
  metrics.count('orders', 1);
  queue.push(new Sync(id));
";
    for (read, removable) in [("first", 2 + 5), ("first, second", 5)] {
        let tail = format!(
            "  audit.note({read});
  const lines = repo.lines().sortBy('name');
  for (const line of lines) {{
    line.price = line.price * 1.2;
    line.save();
  }}
  repo.total = lines.sum('price');
  repo.save();
  mailer.send(repo.owner, new Receipt(repo));
  audit.record(repo.id, 'closed', repo.total);
  return repo.total;
"
        );
        let dir = temp_dir(&format!("constants-{removable}"));
        let middle = "  if (id) {\n    mailer.warn(id);\n  }\n";
        for (name, middle) in [("a", ""), ("b", middle)] {
            let source = format!("export function close(repo, id) {{\n{head}{middle}{tail}}}\n");
            write(&dir, &format!("{name}.ts"), &source);
        }
        let report: Value =
            serde_json::from_slice(&run_in(&["scan", "--json"], &dir).stdout).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        let found = groups_with(&report, "functions", &["a.ts", "b.ts"]);
        assert_eq!(found[0]["removable"], removable, "{read}: {report}");
    }
}

#[test]
fn a_run_is_shared_only_when_every_copy_has_it() {
    let other = TAIL.replace("$order->tax = $order->total / 5;", "unset($order->tax);");
    let bodies = [
        [HEAD, TAIL].concat(),
        [HEAD, MIDDLE, TAIL].concat(),
        [HEAD, &other].concat(),
    ];
    let (group, _) = methods_group("three-copies", &bodies);
    assert_eq!(
        group["removable"],
        (16 - 7) + (12 - 7) + (10 - 7),
        "{group}"
    );
    assert_eq!(
        group["differs"],
        "same lines 7-14, 15-20, 22-26 of the first copy"
    );
}

#[test]
fn a_group_priced_at_nothing_is_still_found_and_hides_nothing() {
    let head = "        $first = $repo->find($id);
        $second = $repo->owner($id);
        $repo->lock($id);
        $logger->info('found', ['id' => $id]);
        $events->dispatch(new Opened($id));
        $cache->forget('orders.' . $id);
        $metrics->count('orders', 1);
        $queue->push(new Sync($id));
        $queue->push(new Audit($id));
        $repo->touch($id);
";
    // Long enough to have been worth merging by the line count, too short to pay as a run.
    let read = "        $audit->note($first, $second);
        $audit->note($id);
        $audit->flag($first);
        $audit->seal($second);
        $audit->file($id);
        $audit->close($id);
";
    let dir = temp_dir("priced-at-nothing");
    for (class, middle) in [("A", ""), ("B", MIDDLE)] {
        let source = format!(
            "<?php\n\nclass {class}\n{{\n    public function close($repo, $id)\n    {{\n{head}{middle}{read}    }}\n}}\n"
        );
        write(&dir, &format!("{class}.php"), &source);
    }
    let report: Value = serde_json::from_slice(&run_in(&["scan", "--json"], &dir).stdout).unwrap();
    let short = text(&run_in(&["scan"], &dir));
    std::fs::remove_dir_all(dir).unwrap();
    let functions = groups_with(&report, "functions", &["A.php", "B.php"]);
    assert_eq!(functions.len(), 1, "{report}");
    assert_eq!(functions[0]["removable"], 0, "{report}");
    assert!(short.contains("statements x2, 10 lines each"), "{short}");
    assert!(!short.contains("functions x2"), "{short}");
}

fn php_class(name: &str, body: &str) -> String {
    format!(
        "<?php\n\nclass {name}\n{{\n    public function up($table)\n    {{\n{body}\n    }}\n}}\n"
    )
}

fn column_steps() -> String {
    ["columns", "rows"]
        .iter()
        .flat_map(|part| {
            OPERATORS.map(|op| format!("        $total = $table->{part} {op} $total;\n"))
        })
        .collect()
}

fn route_file(prefix: &str, last: &str) -> String {
    let routes: String = (0..8)
        .map(|n| {
            format!("    Route::get('/{prefix}{n}', [{prefix}Controller::class, '{prefix}{n}']){last};\n")
        })
        .collect();
    format!("<?php\n\nRoute::middleware('web')->group(function () {{\n{routes}}});\n")
}

fn barrel(prefix: &str) -> String {
    (0..16)
        .map(|n| format!("export {{ {prefix}{n} }} from './{prefix}{n}'\n"))
        .collect()
}

const PANEL: &str = "<template>\n  <div class=\"panel\">\n    <header class=\"panel-header\">\n      <h2 class=\"panel-title\">Panel title</h2>\n      <p class=\"panel-help\">Panel help</p>\n    </header>\n    <section class=\"panel-body\">\n      <label class=\"panel-label\">Panel label</label>\n      <input class=\"panel-input\" type=\"text\" />\n      <span class=\"panel-error\">Panel error</span>\n      <label class=\"panel-label-0\">Panel label0</label>\n      <input class=\"panel-input-0\" type=\"text\" />\n      <label class=\"panel-label-1\">Panel label1</label>\n      <input class=\"panel-input-1\" type=\"text\" />\n      <label class=\"panel-label-2\">Panel label2</label>\n      <input class=\"panel-input-2\" type=\"text\" />\n      <label class=\"panel-label-3\">Panel label3</label>\n      <input class=\"panel-input-3\" type=\"text\" />\n    </section>\n    <footer class=\"panel-footer\">\n      <button class=\"panel-cancel\" type=\"button\">Cancel</button>\n      <button class=\"panel-save\" type=\"submit\">Save</button>\n    </footer>\n  </div>\n</template>\n";

const TSCONFIG: &str = "{\n  // comments, as tsc allows\n  \"compilerOptions\": {\n    \"baseUrl\": \".\",\n    /* \"@/*\": [\"./wrong/*\"] */\n    \"paths\": { \"@/*\": [\"./resources/js/*\"] }\n  }\n}\n";

fn write_files(dir: &std::path::Path, files: &[(&str, String)]) {
    for (name, contents) in files {
        std::fs::create_dir_all(dir.join(name).parent().unwrap()).unwrap();
        write(dir, name, contents);
    }
}

type Case = (&'static str, Vec<(String, String)>, Option<&'static str>);

fn typescript_pair(header: &str) -> Vec<(String, String)> {
    let body: String = (0..12)
        .map(|n| format!("  const part{n} = items.filter((item) => item.kind === {n}).length;\n"))
        .collect();
    let file =
        format!("{header}export function total(items: Item[]) {{\n{body}  return part0;\n}}\n");
    vec![
        ("src/a/total.ts".to_string(), file.clone()),
        ("src/b/total.ts".to_string(), file),
    ]
}

const FRAMES: [&str; 10] = [
    "if (items.length) { log(items); }",
    "for (const x of items) { use(x); }",
    "try { run(items); } catch (e) { fail(e); }",
    "while (items.length > 9) { items.pop(); }",
    "switch (items.length) { case 1: break; default: stop(); }",
    "const copy = [...items].reverse();",
    "const first = items.find((item) => item.id === 1);",
    "if (!items) { throw new Error('none'); }",
    "const sorted = items.sort((a, b) => a.id - b.id);",
    "do { items.shift(); } while (items.length > 5);",
];

fn small_statement(n: usize, tag: &str) -> String {
    match n % 8 {
        0 => format!(
            "const p{n} = count(items, \"{tag}\", {n}).filter((item) => item.kind === {n});"
        ),
        1 => format!(
            "const p{n} = items.map((item) => item.size + {n}).reduce((sum, size) => sum + size, \"{tag}\".length);"
        ),
        2 => format!("if (items.length > {n}) {{ notify(items, \"{tag}\", {n}); }}"),
        3 => format!("const p{n} = [items[0], items[{n}], \"{tag}\"].filter(Boolean).join(\",\");"),
        4 => format!("for (const item of items) {{ total += item.cost * {n}; log(\"{tag}\"); }}"),
        5 => format!("const p{n} = new Map(items.map((item) => [item.id, \"{tag}\"]));"),
        6 => format!("const p{n} = await fetchAll(items, {{ tag: \"{tag}\", limit: {n} }});"),
        _ => format!("while (items.length > {n}) {{ items.pop(); log(\"{tag}\"); }}"),
    }
}

/// `copies` functions that share a run of `lines` statements and nothing else around it.
fn small_runs(folder: &str, copies: usize, lines: usize, identical: bool) -> Vec<(String, String)> {
    (0..copies)
        .map(|copy| {
            let tag = if identical { "same".to_string() } else { format!("t{copy}") };
            let run: String = (0..lines)
                .map(|n| format!("  {}\n", small_statement(n, &tag)))
                .collect();
            let (before, after) = (FRAMES[2 * copy], FRAMES[2 * copy + 1]);
            (
                format!("{folder}/s{copy}.ts"),
                format!("export function {folder}{copy}(items: Item[]) {{\n  {before}\n{run}  {after}\n}}\n"),
            )
        })
        .collect()
}

#[test]
fn code_kept_apart_is_listed_only_with_all() {
    let steps = php_class("Users", &column_steps());
    let ui = "resources/js/components/ui";
    let panels = |folder: &str, contents: &str| {
        [
            (format!("{folder}/first/Panel.vue"), contents.to_string()),
            (format!("{folder}/second/Panel.vue"), contents.to_string()),
        ]
    };
    let two = |a: &str, b: &str, contents: [String; 2]| {
        let [first, second] = contents;
        vec![(a.to_string(), first), (b.to_string(), second)]
    };
    let with_config = |aliases: &str| {
        let mut files = panels(ui, PANEL).to_vec();
        files.push((
            "components.json".to_string(),
            format!("{{\"aliases\": {{{aliases}}}}}"),
        ));
        files.push(("tsconfig.json".to_string(), TSCONFIG.to_string()));
        files
    };
    let marked = format!("<!-- @generated -->\n{PANEL}");
    let deep = format!("{PANEL}<!-- do not edit -->\n");
    let same_routes = route_file("user", "");
    let cases: Vec<Case> = vec![
        (
            "migrations",
            two(
                "database/migrations/a.php",
                "database/migrations/b.php",
                [steps.clone(), steps.clone()],
            ),
            Some("migration"),
        ),
        (
            "one-copy-outside",
            two(
                "database/migrations/a.php",
                "app/b.php",
                [steps.clone(), steps.clone()],
            ),
            None,
        ),
        (
            "ui-alias",
            with_config("\"ui\": \"@/components/ui\""),
            Some("generated"),
        ),
        (
            "components-alias",
            with_config("\"components\": \"@/components\""),
            Some("generated"),
        ),
        ("no-config", panels(ui, PANEL).to_vec(), None),
        ("header", panels("src", &marked).to_vec(), Some("generated")),
        (
            "header-too-deep",
            panels("src", &deep.replace("<!--", "\n\n<!--")).to_vec(),
            None,
        ),
        (
            "cites-a-line",
            typescript_pair("/**\n * @see app/Http/Controllers/UserController.php:19\n */\n"),
            Some("generated"),
        ),
        (
            "cites-a-line-bare",
            typescript_pair("// routes/web.php:12\n"),
            Some("generated"),
        ),
        (
            "cites-in-prose",
            typescript_pair("// the guard at routes/web.php:12 exists to avoid this\n"),
            None,
        ),
        (
            "cites-a-url",
            typescript_pair("// @see https://example.com/app.js:80\n"),
            None,
        ),
        (
            "cites-an-address",
            typescript_pair("// listens on 127.0.0.1:8000\n"),
            None,
        ),
        (
            "cites-too-deep",
            typescript_pair(&format!("{}// routes/web.php:12\n", "\n".repeat(15))),
            None,
        ),
        (
            "routes",
            two(
                "routes/a.php",
                "routes/b.php",
                [route_file("user", ""), route_file("team", "")],
            ),
            Some("declarations"),
        ),
        (
            "identical-routes",
            two(
                "routes/a.php",
                "routes/b.php",
                [same_routes.clone(), same_routes.clone()],
            ),
            None,
        ),
        (
            "small-routes-with-variables",
            two(
                "routes/a.php",
                "routes/b.php",
                [
                    route_file("user", "->name($request)"),
                    route_file("team", "->name($request)"),
                ],
            ),
            Some("declarations"),
        ),
        (
            "barrels",
            two("a/index.ts", "b/index.ts", [barrel("Card"), barrel("Menu")]),
            Some("declarations"),
        ),
    ];
    for (case, files, apart) in cases {
        let dir = temp_dir(&format!("apart-{case}"));
        for (name, contents) in &files {
            write_files(&dir, &[(name, contents.clone())]);
        }
        let report = scan_dir(&dir, &[]);
        let default = text(&run_in(&["scan"], &dir));
        let all = text(&run_in(&["scan", "--all"], &dir));
        std::fs::remove_dir_all(dir).unwrap();
        let group = report["groups"].as_array().unwrap().last().unwrap();
        assert_eq!(group["apart"].as_str(), apart, "{case}: {report}");
        let listed = |output: &str| output.contains("\n[1 ");
        assert!(listed(&all), "{case}: {all}");
        assert_eq!(listed(&default), apart.is_none(), "{case}: {default}");
        if let Some(reason) = apart {
            assert!(all.contains(&format!("({reason})")), "{case}: {all}");
            assert!(default.contains("~0 removable lines"), "{case}: {default}");
            assert!(default.contains("kept apart"), "{case}: {default}");
        }
    }
}

#[test]
fn small_statement_runs_are_kept_apart_unless_identical() {
    let cases = [
        (
            "few-lines",
            small_runs("src", 3, 7, false),
            Some("declarations"),
        ),
        (
            "many-copies",
            small_runs("src", 5, 4, false),
            Some("declarations"),
        ),
        ("three-lines-each", small_runs("src", 3, 8, false), None),
        ("identical", small_runs("src", 3, 7, true), None),
    ];
    for (case, files, apart) in cases {
        let dir = temp_dir(&format!("small-runs-{case}"));
        for (name, contents) in &files {
            write_files(&dir, &[(name, contents.clone())]);
        }
        let report = scan_dir(&dir, &["--level", "exact"]);
        let default = text(&run_in(&["scan", "--level", "exact"], &dir));
        std::fs::remove_dir_all(dir).unwrap();
        let group = &report["groups"][0];
        assert_eq!(group["apart"].as_str(), apart, "{case}: {report}");
        assert_eq!(
            default.contains("\n[1 "),
            apart.is_none(),
            "{case}: {default}"
        );
    }
}

#[test]
fn identical_small_runs_are_ranked_after_the_rest() {
    let dir = temp_dir("small-identical-last");
    let mut files = small_runs("a", 4, 6, true);
    for copy in 0..2 {
        let rows: String = (1..=5)
            .map(|n| {
                format!("  const v{n} = rows.filter((row) => row.flag === {n}).length * {copy};\n")
            })
            .collect();
        files.push((
            format!("pair/p{copy}.ts"),
            format!("export function pair{copy}(rows: Row[]) {{\n{rows}  return v1;\n}}\n"),
        ));
    }
    for (name, contents) in &files {
        write_files(&dir, &[(name, contents.clone())]);
    }
    let report = scan_dir(&dir, &["--level", "exact"]);
    std::fs::remove_dir_all(dir).unwrap();
    let kinds: Vec<&str> = report["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds.first(), Some(&"functions"), "{report}");
    assert_eq!(kinds.last(), Some(&"statements"), "{report}");
}

#[test]
fn hidden_group_does_not_hide_groups_below_it() {
    let dir = temp_dir("apart-reveals");
    let steps = column_steps();
    let part: String = steps
        .lines()
        .take(8)
        .map(|line| format!("{line}\n"))
        .collect();
    let script = |body: &str| format!("<?php\n\nfunction up($table)\n{{\n{body}\n}}\n");
    write_files(
        &dir,
        &[
            ("database/migrations/a.php", script(&steps)),
            ("database/migrations/b.php", script(&steps)),
            (
                "app/Sync.php",
                script(&format!("{part}    return save($total);")),
            ),
        ],
    );
    let default = text(&run_in(&["scan"], &dir));
    std::fs::remove_dir_all(dir).unwrap();
    assert!(default.contains("app/Sync.php"), "{default}");
}

struct Seeded(u64);

impl Seeded {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
}

/// Each inner list is one statement, so a test knows where every statement starts and ends.
fn generated_statements(rng: &mut Seeded, count: usize, vars: &[&str]) -> Vec<Vec<String>> {
    (0..count)
        .map(|_| {
            let mut picked = [""; 3];
            picked.fill_with(|| vars[rng.below(vars.len())]);
            let [a, b, c] = picked;
            let n = rng.below(900);
            match rng.below(10) {
                0 => vec![format!("${a} = ${b} + {n};")],
                1 => vec![format!("${a} = strlen(${b}) * ${c};")],
                2 => vec![format!("${a}[] = [${b}, ${c}, {n}];")],
                3 => vec![format!("${a}->save(${b}, 'key{n}');")],
                4 => vec![
                    format!("if (${a} > {n}) {{"),
                    format!("    ${b} = ${c};"),
                    "}".to_string(),
                ],
                5 => vec![
                    format!("foreach (${a} as ${b}) {{"),
                    format!("    ${c} += ${b};"),
                    "}".to_string(),
                ],
                6 => vec![
                    format!("while (${a} < ${b}) {{"),
                    format!("    ${a}++;"),
                    "}".to_string(),
                ],
                7 => vec![format!("${a} = ${b} ?? max(${c}, {n});")],
                8 => vec![format!("echo ${a} . ${b}->name . ${c};")],
                _ => vec![format!("${a} = new Money(${b}, -${c});")],
            }
        })
        .collect()
}

struct Planted {
    path: &'static str,
    lines: Vec<String>,
    function: (usize, usize),
    statements: Vec<(usize, usize)>,
}

fn planted(path: &'static str, padding: usize, body: &[Vec<String>]) -> Planted {
    let mut lines = vec!["<?php".to_string()];
    lines.extend((0..padding).map(|_| "//".to_string()));
    lines.push(format!("class {}", path.trim_end_matches(".php")));
    lines.push("{".to_string());
    let first = lines.len() + 1;
    lines.push("    public function run($input)".to_string());
    lines.push("    {".to_string());
    let mut statements = Vec::new();
    for statement in body {
        let start = lines.len() + 1;
        lines.extend(statement.iter().map(|line| format!("        {line}")));
        statements.push((start, lines.len()));
        if statement.len() > 1 {
            statements.push((start + 1, start + 1));
        }
    }
    lines.push("    }".to_string());
    let function = (first, lines.len());
    lines.push("}".to_string());
    Planted {
        path,
        lines,
        function,
        statements,
    }
}

fn generated_project(seed: u64) -> Vec<Planted> {
    const VARS: [&str; 5] = ["total", "rows", "item", "limit", "carry"];
    const RENAMED: [&str; 5] = ["sum", "records", "entry", "ceiling", "spare"];
    let mut rng = Seeded(seed);
    let count = 8 + rng.below(13);
    let state = rng.0;
    let original = generated_statements(&mut rng, count, &VARS);
    let renamed = generated_statements(&mut Seeded(state), count, &RENAMED);
    let mut near = original.clone();
    near.insert(count / 2, vec!["report($input);".to_string()]);
    let mut borrower = generated_statements(&mut rng, 6, &VARS);
    borrower.extend_from_slice(&original[1..7]);
    let other = generated_statements(&mut rng, count, &VARS);
    [
        ("Original.php", original),
        ("Renamed.php", renamed),
        ("Near.php", near),
        ("Borrower.php", borrower),
        ("Other.php", other),
    ]
    .into_iter()
    .enumerate()
    .map(|(padding, (path, body))| planted(path, padding, &body))
    .collect()
}

/// A line with its variables, numbers and class name blanked: what an exact match may change.
fn skeleton(line: &str) -> String {
    let mut out = String::new();
    let mut blanking = false;
    for letter in line.trim().chars() {
        if blanking && (letter.is_ascii_alphanumeric() || letter == '_') {
            continue;
        }
        blanking = letter == '$' || letter.is_ascii_digit();
        out.push(if letter.is_ascii_digit() { '0' } else { letter });
    }
    out
}

fn assert_ranges_are_planted(seed: u64, project: &[Planted], group: &Value) {
    let mut bodies = Vec::new();
    for member in group["members"].as_array().unwrap() {
        let path = member["path"].as_str().unwrap();
        let file = project.iter().find(|file| file.path == path).unwrap();
        let start = member["start"].as_u64().unwrap() as usize;
        let end = member["end"].as_u64().unwrap() as usize;
        if group["kind"] == "functions" {
            assert_eq!((start, end), file.function, "seed {seed} {path}: {group}");
        } else {
            let starts = file.statements.iter().any(|span| span.0 == start);
            let ends = file.statements.iter().any(|span| span.1 == end);
            assert!(starts && ends && start <= end, "seed {seed}: {group}");
        }
        let body: Vec<String> = file.lines[start - 1..end]
            .iter()
            .map(|l| skeleton(l))
            .collect();
        bodies.push(body);
    }
    if group["tier"] == "exact" {
        assert!(
            bodies.windows(2).all(|pair| pair[0] == pair[1]),
            "seed {seed}: {group}"
        );
    }
}

#[test]
fn generated_projects_keep_the_rules() {
    for seed in [1, 7, 42, 1234, 99991] {
        let dir = temp_dir(&format!("property-{seed}"));
        let project = generated_project(seed);
        for file in &project {
            write(&dir, file.path, &file.lines.join("\n"));
        }
        for level in ["exact", "similar"] {
            let args = ["scan", "--level", level, "--json"];
            let first = run_in(&args, &dir).stdout;
            assert!(first == run_in(&args, &dir).stdout, "seed {seed} {level}");
            let report: Value = serde_json::from_slice(&first).unwrap();
            let together = groups_listing(&report, &["Original.php"]);
            assert!(!together.is_empty(), "seed {seed} {level}: {report}");
            assert_eq!(
                together,
                groups_listing(&report, &["Renamed.php"]),
                "seed {seed} {level}"
            );
            for group in report["groups"].as_array().unwrap() {
                assert_ranges_are_planted(seed, &project, group);
                let count = |name: &str| group[name].as_u64().unwrap();
                let members = group["members"].as_array().unwrap().len() as u64;
                assert!(
                    count("removable") <= (members - 1) * count("lines"),
                    "seed {seed}: {group}"
                );
            }
        }
        assert!(
            run_in(&["scan"], &dir).stdout == run_in(&["scan"], &dir).stdout,
            "seed {seed}"
        );
        std::fs::remove_file(dir.join("Borrower.php")).unwrap();
        std::fs::remove_file(dir.join("Near.php")).unwrap();
        std::fs::remove_file(dir.join("Other.php")).unwrap();
        let alone: Value =
            serde_json::from_slice(&run_in(&["scan", "--level", "exact", "--json"], &dir).stdout)
                .unwrap();
        let pair = ["Original.php", "Renamed.php"];
        let whole = groups_with(&alone, "functions", &pair);
        assert_eq!(whole.len(), 1, "seed {seed}: {alone}");
        assert_eq!(whole[0]["tier"], "exact", "seed {seed}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

const DISMISSED: &str = ".lyrebird-dismissed";

fn listing_pair(name: &str) -> std::path::PathBuf {
    project(name, &[("A.php", listing("A")), ("B.php", listing("B"))])
}

fn scan_text(dir: &std::path::Path, extra: &[&str]) -> String {
    text(&run_in(&[&["scan"], extra].concat(), dir))
}

fn ids(dir: &std::path::Path, extra: &[&str]) -> Vec<String> {
    let report = scan_dir(dir, extra);
    let groups = report["groups"].as_array().unwrap().iter();
    groups
        .map(|group| group["id"].as_str().unwrap().to_string())
        .collect()
}

fn dismiss(dir: &std::path::Path, ids: &[&str]) -> Output {
    run(&[&["dismiss"], ids, &["--root", dir.to_str().unwrap()]].concat())
}

/// The listed groups of a text report, each with its header and members.
fn entries(output: &str) -> Vec<String> {
    let mut entries: Vec<String> = Vec::new();
    for line in output.lines() {
        match entries.last_mut() {
            _ if line.starts_with('[') => entries.push(line.to_string()),
            Some(entry) if line.starts_with("  ") => *entry += line,
            _ => {}
        }
    }
    entries
}

fn copy_of_fixtures(name: &str) -> std::path::PathBuf {
    fn copy(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let path = entry.unwrap().path();
            let target = to.join(path.file_name().unwrap());
            match path.is_dir() {
                true => copy(&path, &target),
                false => drop(std::fs::copy(&path, &target).unwrap()),
            }
        }
    }
    let dir = temp_dir(name);
    copy(std::path::Path::new(FIXTURES), &dir);
    dir
}

#[test]
fn dismissed_group_is_hidden_and_counted() {
    let dir = listing_pair("dismiss-hidden");
    let found = ids(&dir, &[]);
    assert_eq!(found.len(), 1, "{found:?}");
    let id = &found[0];
    assert!(id.len() == 8 && u32::from_str_radix(id, 16).is_ok(), "{id}");
    let before = scan_text(&dir, &[]);
    assert!(before.contains(&format!("[1 {id}] ")), "{before}");

    write(
        &dir,
        DISMISSED,
        &format!("# why\n\n{id} two tables, on purpose\n"),
    );
    let after = scan_text(&dir, &[]);
    let json = ids(&dir, &[]);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(!after.contains(id.as_str()), "{after}");
    assert!(after.contains(" 0 groups, ~0 removable lines"), "{after}");
    let footer = "# 1 dismissed group hidden (.lyrebird-dismissed)\n";
    assert!(after.contains(footer), "{after}");
    assert!(json.is_empty(), "{json:?}");
}

#[test]
fn dismissed_group_is_not_counted_at_the_next_level() {
    let dir = temp_dir("dismiss-next-level");
    write(&dir, "A.php", &listing("A"));
    let longer = listing("B").replace("$sort = ", "$this->log($request);\n        $sort = ");
    write(&dir, "B.php", &longer);
    let note = "more groups with --level similar";
    let before = scan_text(&dir, &["--level", "exact"]);
    assert!(before.contains(note), "{before}");
    for id in ids(&dir, &[]) {
        assert!(dismiss(&dir, &[&id]).status.success());
    }
    let after = scan_text(&dir, &["--level", "exact"]);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(!after.contains(note), "{after}");
}

#[test]
fn dismissal_survives_moved_lines_and_renamed_file() {
    let dir = listing_pair("dismiss-survives");
    let id = ids(&dir, &[]).remove(0);
    assert!(dismiss(&dir, &[&id]).status.success());
    let moved = listing("B")
        .replace("class B\n{\n", "class B\n{\n\n    public $other;\n\n\n")
        .replace(
            "        $sort = ",
            "        // newest first\n        $sort   =   ",
        );
    std::fs::remove_file(dir.join("B.php")).unwrap();
    write(&dir, "Renamed.php", &moved);
    let hidden = scan_text(&dir, &[]);
    std::fs::remove_file(dir.join(DISMISSED)).unwrap();
    let found = ids(&dir, &[]);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(hidden.contains("# 1 dismissed group hidden"), "{hidden}");
    assert_eq!(found, [id]);
}

#[test]
fn dismissal_lapses_when_the_code_changes() {
    let renamed_value = |class: &str| listing(class).replace("'desc'", "'asc'");
    let other_operator = |class: &str| listing(class).replace("'created_at')", "'created_at' . 1)");
    let flipped = |class: &str| other_operator(class).replace(" . 1)", " + 1)");
    type Copies = Vec<(&'static str, String)>;
    let cases: [(&str, Copies, Copies); 3] = [
        ("token", vec![], vec![("A.php", renamed_value("A"))]),
        (
            "operator",
            vec![
                ("A.php", other_operator("A")),
                ("B.php", other_operator("B")),
            ],
            vec![("A.php", flipped("A")), ("B.php", flipped("B"))],
        ),
        ("third copy", vec![], vec![("C.php", listing("C"))]),
    ];
    for (name, first, then) in cases {
        let dir = listing_pair(&format!("dismiss-lapses-{}", name.replace(' ', "-")));
        write_files(&dir, &first);
        let id = ids(&dir, &[]).remove(0);
        assert!(dismiss(&dir, &[&id]).status.success());
        write_files(&dir, &then);
        let found = ids(&dir, &[]);
        std::fs::remove_dir_all(dir).unwrap();
        assert!(
            !found.is_empty() && !found.contains(&id),
            "{name}: {found:?}"
        );
    }
}

const CARD: &str = "export function Card({ items }) {
  const total = items.length;
  const label = total > 1 ? 'two or more' : 'one';
  const names = items.map((item) => item.name).join(', ');
  return (
    <section className=\"card\">
      <h2>All the items</h2>
      <p title={names}>{label}</p>
    </section>
  );
}
";

#[test]
fn dismissal_counts_spaces_in_text_but_not_in_layout() {
    let php = listing("A").replace("'desc'", "'newest first'");
    let vue = template(PAGER);
    let tsx = CARD.to_string();
    for (name, file, source, from, to, kept) in [
        ("string", "php", &php, "newest first", "newestfirst", false),
        (
            "markup",
            "vue",
            &vue,
            "Where you are",
            "Whereyou are",
            false,
        ),
        ("jsx", "tsx", &tsx, "All the items", "All theitems", false),
        (
            "jsx string",
            "tsx",
            &tsx,
            "two or more",
            "two  or more",
            false,
        ),
        (
            "markup wrapped",
            "vue",
            &vue,
            "Page {{",
            "Page\n    {{",
            true,
        ),
        (
            "jsx wrapped",
            "tsx",
            &tsx,
            ">All the items<",
            ">\n        All the\n        items\n      <",
            true,
        ),
    ] {
        let dir = temp_dir(&format!("dismiss-spaces-{}", name.replace(' ', "-")));
        let copies = [format!("A.{file}"), format!("B.{file}")];
        for copy in &copies {
            write(&dir, copy, source);
        }
        let id = ids(&dir, &[]).remove(0);
        assert!(source.contains(from), "{name}");
        for copy in &copies {
            write(&dir, copy, &source.replace(from, to));
        }
        let found = ids(&dir, &[]);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(found.contains(&id), kept, "{name}: {id} {found:?}");
    }
}

#[test]
fn from_continues_where_the_page_stopped() {
    let whole = scan_text(std::path::Path::new(FIXTURES), &["--budget", "100000"]);
    let first = scan_text(std::path::Path::new(FIXTURES), &["--budget", "800"]);
    let next = first
        .split("; next: --from ")
        .nth(1)
        .and_then(|rest| rest.split(',').next())
        .expect(&first);
    assert!(first.contains(", or --all\n"), "{first}");
    let rest = scan_text(
        std::path::Path::new(FIXTURES),
        &["--budget", "100000", "--from", next],
    );
    assert!(
        entries(&rest)[0].starts_with(&format!("[{next} ")),
        "{rest}"
    );
    assert_eq!([entries(&first), entries(&rest)].concat(), entries(&whole));
}

#[test]
fn numbers_hold_after_a_dismissal() {
    let dir = copy_of_fixtures("dismiss-numbers");
    let whole = entries(&scan_text(&dir, &["--budget", "100000"]));
    let id = whole[0].split([' ', ']']).nth(1).unwrap();
    assert!(dismiss(&dir, &[id]).status.success());
    let after = entries(&scan_text(&dir, &["--budget", "100000"]));
    let from = entries(&scan_text(&dir, &["--budget", "100000", "--from", "3"]));
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(after, whole[1..]);
    assert_eq!(from, whole[2..]);
}

#[test]
fn a_page_with_no_room_does_not_point_at_itself() {
    let output = scan_text(std::path::Path::new(FIXTURES), &["--budget", "300"]);
    assert!(
        output.contains("use --all or a larger --budget"),
        "{output}"
    );
}

#[test]
fn dismiss_writes_each_id_once_and_refuses_bad_ones() {
    let dir = temp_dir("dismiss-writes");
    write(&dir, DISMISSED, "# kept\n0000000a note");
    assert!(
        dismiss(&dir, &["0000000b", "0000000a", "0000000b"])
            .status
            .success()
    );
    let written = std::fs::read_to_string(dir.join(DISMISSED)).unwrap();
    assert_eq!(written, "# kept\n0000000a note\n0000000b\n");
    for bad in ["xyz", "a1b2c3d", "A1B2C3D4G", "0000000g"] {
        let output = dismiss(&dir, &["0000000c", bad]);
        assert_eq!(output.status.code(), Some(2), "{bad}: {output:?}");
        let unchanged = std::fs::read_to_string(dir.join(DISMISSED)).unwrap();
        assert_eq!(unchanged, written, "{bad}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn from_that_cannot_be_served_is_an_error() {
    for extra in [
        &["--from", "99"][..],
        &["--from", "0"],
        &["--from", "2", "--json"],
    ] {
        let output = run_in(&[&["scan"], extra].concat(), std::path::Path::new(FIXTURES));
        assert_eq!(output.status.code(), Some(2), "{extra:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{extra:?}: {output:?}");
    }
}

#[test]
fn unused_ignores_names_written_in_a_dismissal() {
    let parcel = class("class Parcel", &[priced("priceFor", "parcel")]);
    let note = "0000000a priceFor stays\n".to_string();
    let dir = unused_repo_of_methods("dismiss-note", &[("Parcel.php", parcel)]);
    write(&dir, DISMISSED, &note);
    git(&dir, &["add", "-A"]);
    let output = text(&run_in(&["unused"], &dir));
    std::fs::remove_dir_all(dir).unwrap();
    assert!(output.contains("priceFor"), "{output}");
}

fn rules_file(class: &str, rules: &str) -> String {
    format!(
        "<?php\n\nclass {class}\n{{\n    public function rules(): array\n    {{\n        return [\n{rules}        ];\n    }}\n}}\n"
    )
}

#[test]
fn identical_short_functions_are_found_in_a_large_project() {
    let dir = temp_dir("identical-short");
    let rules = "            'title' => ['required', 'string', 'min:3', 'max:80', 'unique:posts,title', 'regex:/^[A-Za-z][A-Za-z0-9 ]*$/'],\n            'status' => ['required', new Enum(PostStatus::class)],\n";
    write(&dir, "StorePost.php", &rules_file("StorePost", rules));
    write(&dir, "CreatePost.php", &rules_file("CreatePost", rules));
    let strict = "            'status' => ['required', new Enum(PostStatus::class)],\n"
        .replace("'required'", "true");
    write(&dir, "StrictPost.php", &rules_file("StrictPost", &strict));
    write(
        &dir,
        "LoosePost.php",
        &rules_file("LoosePost", &strict.replace("true", "false")),
    );
    for index in 0..40 {
        let filler =
            format!("            'field{index}' => ['required', 'string', 'max:{index}'],\n");
        write(
            &dir,
            &format!("Filler{index}.php"),
            &rules_file(&format!("Filler{index}"), &filler),
        );
    }
    let report: Value =
        serde_json::from_slice(&run_in(&["scan", "--json", "--all"], &dir).stdout).unwrap();
    assert_eq!(
        groups_listing(&report, &["StorePost.php", "CreatePost.php"]).len(),
        1
    );
    assert!(groups_listing(&report, &["StrictPost.php", "LoosePost.php"]).is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

const COMPONENT: &str = "<template>\n  <div class=\"card\">Card</div>\n</template>\n\n<script setup>\nconst title = 1\n</script>\n";

fn vue_repo(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
    let files: Vec<(&str, String)> = files
        .iter()
        .map(|(path, contents)| (*path, contents.to_string()))
        .collect();
    unused_repo(name, &files)
}

/// A repository that imports its components by file name, as most Vite and Inertia apps do.
const EXPLICITLY_IMPORTED: [(&str, &str); 7] = [
    (
        "resources/js/main.ts",
        "import A from './shared/Alpha.vue'\nimport B from './shared/Bravo.vue'\nimport C from './shared/Charlie.vue'\nimport D from './shared/Delta.vue'\nimport E from './shared/Echo.vue'\nimport F from './shared/Foxtrot.vue'\n",
    ),
    ("resources/js/shared/Alpha.vue", COMPONENT),
    ("resources/js/shared/Bravo.vue", COMPONENT),
    ("resources/js/shared/Charlie.vue", COMPONENT),
    ("resources/js/shared/Delta.vue", COMPONENT),
    ("resources/js/shared/Echo.vue", COMPONENT),
    ("resources/js/shared/Foxtrot.vue", COMPONENT),
];

#[test]
fn unused_lists_no_vue_component_where_the_repo_rarely_imports_them_by_file_name() {
    let tag = |name: &str| format!("<template>\n  <{name} />\n</template>\n");
    let index = format!(
        "{}{}{}",
        tag("FormsImportPicker"),
        tag("Alpha"),
        tag("Bravo")
    );
    let files: Vec<(&str, String)> = vec![
        ("client/pages/index.vue", index),
        ("client/pages/templates/[slug].vue", COMPONENT.to_string()),
        ("client/pages/about.vue", COMPONENT.to_string()),
        ("client/components/Alpha.vue", COMPONENT.to_string()),
        ("client/components/Bravo.vue", COMPONENT.to_string()),
        (
            "client/components/content/ProseH2.vue",
            COMPONENT.to_string(),
        ),
        (
            "client/components/forms/import/Picker.vue",
            COMPONENT.to_string(),
        ),
        ("client/components/Editor.client.vue", COMPONENT.to_string()),
        (
            "client/plugins/setup.ts",
            "import Alpha from '../components/Alpha.vue'\n".to_string(),
        ),
    ];
    let dir = unused_repo("unused-vue-auto-registered", &files);
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    let listed = text(&output);
    assert!(!listed.contains("component"), "{listed}");
    let warning = String::from_utf8_lossy(&output.stderr);
    assert!(warning.contains("1 of 7"), "{warning}");
    assert!(output.status.success());
}

#[test]
fn unused_lists_vue_components_nothing_refers_to() {
    for (label, files, expected) in [
        (
            "plain",
            vec![("resources/js/components/OldCard.vue", COMPONENT)],
            vec!["resources/js/components/OldCard.vue:1-7 component OldCard"],
        ),
        (
            "index names its folder",
            vec![("resources/js/Widgets/index.vue", COMPONENT)],
            vec!["resources/js/Widgets/index.vue:1-7 component Widgets"],
        ),
        (
            "a search covers only its folder",
            vec![
                (
                    "resources/js/app.ts",
                    "import.meta.glob('./Pages/**/*.vue')\n",
                ),
                ("resources/js/Pages/Home.vue", COMPONENT),
                ("resources/js/components/OldCard.vue", COMPONENT),
            ],
            vec!["resources/js/components/OldCard.vue:1-7 component OldCard"],
        ),
        (
            "a built name covers only what it ends like",
            vec![
                ("resources/js/app.ts", "const tag = `${kind}-fieldtype`\n"),
                ("resources/js/fields/TextFieldtype.vue", COMPONENT),
                ("resources/js/fields/OldCard.vue", COMPONENT),
            ],
            vec!["resources/js/fields/OldCard.vue:1-7 component OldCard"],
        ),
        (
            "what a script loads or builds is never a class",
            vec![
                (
                    "resources/js/app.ts",
                    "import.meta.glob('@/**/*.vue')\nconst tag = `sharp-${kind}`\n",
                ),
                ("app/SharpOld.php", "<?php\nclass SharpOld\n{\n}\n"),
            ],
            vec!["app/SharpOld.php:2-4 class SharpOld"],
        ),
        (
            "what follows a dot is not the name",
            vec![
                ("resources/js/components/Old.client.vue", COMPONENT),
                ("resources/js/components/Used.client.vue", COMPONENT),
                (
                    "resources/js/use.ts",
                    "import Used from './components/Used.client.vue'\n",
                ),
            ],
            vec!["resources/js/components/Old.client.vue:1-7 component Old"],
        ),
        (
            "a bracketed route is never listed",
            vec![
                ("resources/js/pages/[slug].vue", COMPONENT),
                ("resources/js/pages/forms/[id]/index.vue", COMPONENT),
                ("resources/js/pages/[...all].vue", COMPONENT),
            ],
            vec![],
        ),
    ] {
        let mut files = files;
        files.extend(EXPLICITLY_IMPORTED);
        let dir = vue_repo("unused-vue-listed", &files);
        let output = run_in(&["unused"], &dir);
        let listed = text(&output)
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(str::to_string)
            .collect::<Vec<_>>();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(listed, expected, "{label}");
        let header = text(&output).lines().next().unwrap_or_default().to_string();
        if expected.iter().all(|line| line.contains(" component ")) && !expected.is_empty() {
            assert!(header.contains(": 1 components, "), "{label}: {header}");
        }
    }
}

#[test]
fn unused_leaves_vue_components_alone_when_something_may_use_them() {
    let own_name = "<script>\nexport default { name: 'OldCard' }\n</script>\n";
    let uses_kebab = "<template>\n  <old-card />\n</template>\n";
    let dynamic_tag = "<template>\n  <component :is=\"`${kind}-fieldtype`\" />\n</template>\n";
    for (label, files) in [
        (
            "import",
            vec![
                ("a/OldCard.vue", COMPONENT),
                ("app.ts", "import OldCard from './OldCard.vue'\n"),
            ],
        ),
        (
            "kebab tag in another component",
            vec![
                ("a/OldCard.vue", COMPONENT),
                ("a/Other.vue", uses_kebab),
                ("app.ts", "import './a/Other.vue'\n"),
            ],
        ),
        (
            "kebab tag in a Blade view",
            vec![
                ("a/OldCard.vue", COMPONENT),
                ("resources/views/home.blade.php", "<old-card></old-card>\n"),
            ],
        ),
        (
            "async component",
            vec![
                ("a/OldCard.vue", COMPONENT),
                (
                    "app.ts",
                    "const c = defineAsyncComponent(() => import('./a/OldCard.vue'))\n",
                ),
            ],
        ),
        (
            "router alias import",
            vec![
                ("a/OldCard.vue", COMPONENT),
                (
                    "router.ts",
                    "const r = { component: () => import('@/a/OldCard.vue') }\n",
                ),
            ],
        ),
        (
            "barrel",
            vec![
                ("a/OldCard.vue", COMPONENT),
                (
                    "index.ts",
                    "export { default as OldCard } from './OldCard.vue'\n",
                ),
            ],
        ),
        (
            "glob",
            vec![
                ("js/Pages/Admin/Home.vue", COMPONENT),
                (
                    "js/app.ts",
                    "const p = import.meta.glob('./Pages/**/*.vue')\n",
                ),
            ],
        ),
        (
            "eager glob",
            vec![
                ("js/Pages/Home.vue", COMPONENT),
                (
                    "js/app.ts",
                    "const p = import.meta.globEager('./Pages/*.vue')\n",
                ),
            ],
        ),
        (
            "dynamic import path",
            vec![
                ("js/Pages/Home.vue", COMPONENT),
                (
                    "js/app.ts",
                    "const resolve = name => import(`./Pages/${name}.vue`)\n",
                ),
            ],
        ),
        (
            "concatenated import path",
            vec![
                ("js/Pages/Home.vue", COMPONENT),
                (
                    "js/app.js",
                    "const resolve = name => import('./Pages/' + name + '.vue')\n",
                ),
            ],
        ),
        (
            "require.context",
            vec![
                ("js/components/OldCard.vue", COMPONENT),
                (
                    "js/app.js",
                    "require.context('./components', true, /\\.vue$/)\n",
                ),
            ],
        ),
        (
            "alias glob",
            vec![
                ("js/deep/er/OldCard.vue", COMPONENT),
                ("js/app.ts", "import.meta.glob('@/**/*.vue')\n"),
            ],
        ),
        (
            "built in a template",
            vec![
                ("js/fields/TextFieldtype.vue", COMPONENT),
                ("js/Form.vue", dynamic_tag),
                ("js/app.ts", "import './Form.vue'\n"),
            ],
        ),
        (
            "built by joining",
            vec![
                ("js/icons/IconHome.vue", COMPONENT),
                ("js/app.ts", "const name = 'icon-' + page\n"),
            ],
        ),
        (
            "imported as its folder",
            vec![
                ("js/Widgets/index.vue", COMPONENT),
                ("js/app.ts", "import Widgets from './Widgets'\n"),
            ],
        ),
        ("names itself", vec![("js/OldCard.vue", own_name)]),
    ] {
        let mut files = files;
        files.extend(EXPLICITLY_IMPORTED);
        let dir = vue_repo("unused-vue-quiet", &files);
        let output = run_in(&["unused"], &dir);
        let listed = text(&output)
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(str::to_string)
            .collect::<Vec<_>>();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(listed, Vec::<String>::new(), "{label}");
    }
}

#[test]
fn scan_marks_markup_inside_an_unused_vue_component() {
    let dir = pages(
        "scan-unused-vue",
        &[
            ("OldPager.vue", PAGER.to_string()),
            ("Pager.vue", PAGER.to_string()),
        ],
    );
    write(&dir, "app.ts", "import Pager from './Pager.vue'\n");
    for (file, contents) in EXPLICITLY_IMPORTED {
        std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        write(&dir, file, contents);
    }
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["add", "-A"]);
    let plain = text(&run_in(&["scan"], &dir));
    std::fs::remove_dir_all(dir).unwrap();
    assert!(
        plain.contains("OldPager.vue:6-16 <div> (unused)"),
        "{plain}"
    );
    assert!(plain.contains("Pager.vue:6-16 <div>\n"), "{plain}");
}

fn lines(rows: &[&str]) -> String {
    format!("{}\n", rows.join("\n"))
}

fn typescript_repo(name: &str, files: &[(&str, String)]) -> std::path::PathBuf {
    let mut all = vec![("package.json", "{\"private\": true}\n".to_string())];
    all.extend(
        files
            .iter()
            .map(|(path, contents)| (*path, contents.clone())),
    );
    unused_repo(name, &all)
}

#[test]
fn unused_lists_typescript_exports_nothing_imports() {
    let util = lines(&[
        "export function formatName(name: string): string {",
        "  return name.trim();",
        "}",
        "",
        "export function shout(text: string): string {",
        "  const loud = text.toUpperCase();",
        "  return loud + '!';",
        "}",
        "",
        "export const LIMIT = 10;",
        "",
        "export type Unused = { id: number };",
        "",
        "export interface Shape {",
        "  sides: number;",
        "}",
        "",
        "export enum Mode {",
        "  Fast,",
        "  Slow,",
        "}",
        "",
        "export class Box {",
        "  width = 1;",
        "}",
        "",
        "export default function Page() {",
        "  return 1;",
        "}",
        "",
        "export { formatName as fmt };",
        "",
        "export const lazyLength = (items: string[]) =>",
        "  items.length +",
        "  0;",
    ]);
    let dir = typescript_repo(
        "unused-ts-plain",
        &[
            ("src/util.ts", util),
            (
                "src/main.ts",
                "import { formatName } from './util';\nconsole.log(formatName('a'));\n".to_string(),
            ),
        ],
    );
    let output = run_in(&["unused"], &dir);
    let root = dir.canonicalize().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        text(&output),
        format!(
            "# lyrebird {} unused {}: 6 functions, ~18 lines that nothing in this repo refers to. Callers outside it are not checked.\n\
             src/util.ts:5-8 shout\n\
             src/util.ts:18-21 Mode\n\
             src/util.ts:14-16 Shape\n\
             src/util.ts:23-25 Box\n\
             src/util.ts:33-35 lazyLength\n\
             src/util.ts:12-12 Unused\n",
            env!("CARGO_PKG_VERSION"),
            root.display()
        )
    );
}

#[test]
fn unused_leaves_typescript_exports_alone_when_something_may_use_them() {
    let one = |name: &str| format!("export function {name}() {{}}\n");
    let main = lines(&[
        "import { usedFetcher } from '@/lib/fetchers';",
        "import { fromBarrel } from './barrel';",
        "import Card from './Card.vue';",
        "import * as icons from './icons';",
        "import './util';",
        "import './client';",
        "import './ambient';",
        "import '@/components/ui/button';",
        "import './route';",
        "import './registered';",
        "const legacy = require('./legacy');",
        "const lazy = import('./lazy');",
        "console.log(usedFetcher, fromBarrel, Card, legacy.other, lazy.other, Object.values(icons));",
    ]);
    let card = "<template><div /></template>\n<script setup lang=\"ts\">\nimport { cardLive } from './card-helper'\nconsole.log(cardLive)\n</script>\n";
    let files = [
        ("src/main.ts", main),
        ("src/Card.vue", card.to_string()),
        (
            "src/card-helper.ts",
            format!("{}{}", one("cardLive"), one("cardDead")),
        ),
        (
            "src/instrumentation.ts",
            "export function onRequestError() {}\n".to_string(),
        ),
        (
            "src/client.ts",
            format!("// Generated by openapi-ts\n{}", one("generatedOne")),
        ),
        (
            "components.json",
            "{\"aliases\": {\"ui\": \"@/components/ui\"}}\n".to_string(),
        ),
        (
            "tsconfig.json",
            "{\"compilerOptions\": {\"paths\": {\"@/*\": [\"./src/*\"]}}}\n".to_string(),
        ),
        ("src/components/ui/button.ts", one("buttonStyles")),
        (
            "src/ambient.d.ts",
            "export interface Ambient {}\n".to_string(),
        ),
        (
            "src/util.ts",
            format!("{}{}", one("testedOnly"), one("configNamed")),
        ),
        (
            "src/util.test.ts",
            "import { testedOnly } from './util';\ntestedOnly;\n".to_string(),
        ),
        (
            "app.config.json",
            "{\"hook\": \"configNamed\"}\n".to_string(),
        ),
        (
            "src/barrel/index.ts",
            "export * from './inner';\n".to_string(),
        ),
        (
            "src/barrel/inner.ts",
            "export function fromBarrel() {}\n".to_string(),
        ),
        (
            "src/lib/fetchers/index.ts",
            format!("{}{}", one("usedFetcher"), one("deadFetcher")),
        ),
        (
            "src/registered.ts",
            "@ExtraModel()\nexport class Decorated {}\nexport const tableRelations = relations(table, () => ({}));\nexport const LIMIT = 10;\n".to_string(),
        ),
        ("src/legacy.ts", one("legacyDead")),
        ("src/lazy.ts", one("lazyDead")),
        ("src/icons.ts", format!("{}{}", one("iconA"), one("iconB"))),
        ("src/route.ts", one("ROUTED_DEAD")),
        ("src/api/posts/route.ts", one("PATCH")),
    ];
    let dir = typescript_repo("unused-ts-quiet", &files);
    let output = run_in(&["unused"], &dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        listed_unused(&output),
        [
            "cardDead",
            "lazyDead",
            "legacyDead",
            "deadFetcher",
            "ROUTED_DEAD"
        ]
    );
}

#[test]
fn unused_leaves_exports_of_a_module_read_by_key_alone() {
    let one = |name: &str| format!("export function {name}() {{}}\n");
    let two = format!("{}{}", one("alpha"), one("beta"));
    let cases = [
        (
            "namespace read by key through a barrel",
            "import * as api from './api';\nconsole.log(api[process.argv[2]]);\n",
            vec![("src/api/index.ts", "export * from './users';\n".to_string())],
            vec!["deadOther"],
        ),
        (
            "import() result read by key",
            "async function run(key: string) {\n  const m = await import('./x');\n  m[key]();\n}\nrun('gamma');\n",
            vec![],
            vec!["deadOther"],
        ),
        (
            "keys of a required module",
            "for (const name of Object.keys(require('./x'))) console.log(name);\n",
            vec![],
            vec!["deadOther"],
        ),
        (
            "named import leaves the others",
            "import { alpha } from './x';\nconsole.log(alpha);\n",
            vec![],
            vec!["beta", "deadOther"],
        ),
        (
            "lazy loader leaves everything",
            "const lazyPage = () => import('./x');\nfunction lazyPart() {\n  return import('./x');\n}\nconsole.log(lazyPage, lazyPart);\n",
            vec![],
            vec!["alpha", "beta", "deadOther"],
        ),
        (
            "member access of a require leaves the others",
            "const m = require('./x');\nm.alpha();\n",
            vec![],
            vec!["beta", "deadOther"],
        ),
    ];
    for (label, main, extra, expected) in cases {
        let mut files = vec![
            ("src/main.ts", format!("import './other';\n{main}")),
            ("src/other.ts", one("deadOther")),
            ("src/x.ts", two.clone()),
            ("src/api/users.ts", one("listUsers")),
        ];
        files.extend(extra);
        let dir = typescript_repo("unused-ts-by-key", &files);
        let output = run_in(&["unused"], &dir);
        std::fs::remove_dir_all(dir).unwrap();
        let mut listed = listed_unused(&output);
        listed.sort();
        assert_eq!(listed, expected, "{label}");
    }
}

#[test]
fn unused_is_quiet_on_published_packages_with_one_warning() {
    let one = |name: &str| format!("export function {name}() {{}}\n");
    let published = [
        (
            "packages/ui/package.json",
            "{\"name\": \"@acme/ui\", \"exports\": {\".\": \"./src/index.ts\"}}\n".to_string(),
        ),
        (
            "packages/core/package.json",
            "{\"name\": \"@acme/core\", \"main\": \"./dist/index.js\"}\n".to_string(),
        ),
    ];
    let rest = [
        ("apps/web/package.json", "{\"private\": true}\n".to_string()),
        ("apps/web/src/page.ts", one("webDead")),
        (
            "apps/web/src/main.ts",
            "import './page';\nimport '@acme/ui/src/button';\nimport '@acme/core/src/core';\n"
                .to_string(),
        ),
        ("packages/ui/src/button.ts", one("uiDead")),
        ("packages/core/src/core.ts", one("coreDead")),
    ];
    for (label, with_packages, expected, warning) in [
        (
            "published",
            true,
            vec!["webDead"],
            Some("in 2 published packages"),
        ),
        ("none", false, vec!["webDead", "coreDead", "uiDead"], None),
    ] {
        let mut files = rest.to_vec();
        if with_packages {
            files.extend(published.clone());
        }
        let dir = typescript_repo("unused-ts-published", &files);
        let output = run_in(&["unused"], &dir);
        std::fs::remove_dir_all(dir).unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(listed_unused(&output), expected, "{label}");
        assert_eq!(
            stderr.matches("warning:").count(),
            usize::from(warning.is_some()),
            "{label}: {stderr}"
        );
        if let Some(warning) = warning {
            assert!(stderr.contains(warning), "{label}: {stderr}");
        }
    }
}

#[test]
fn scan_marks_an_unused_typescript_export() {
    let body = |name: &str| {
        lines(&[
            &format!("export function {name}(items: number[], tax: number) {{"),
            "  let sum = 0;",
            "  for (const item of items) {",
            "    if (item > 100) {",
            "      sum += item * 2;",
            "    } else {",
            "      sum += item;",
            "    }",
            "  }",
            "  const taxed = sum + sum * tax;",
            "  return Math.round(taxed * 100) / 100;",
            "}",
        ])
    };
    let dir = typescript_repo(
        "scan-unused-ts",
        &[
            ("src/live.ts", body("priceLive")),
            ("src/dead.ts", body("priceDead")),
            (
                "src/main.ts",
                "import { priceLive } from './live';\nimport './dead';\npriceLive([1], 0.2);\n"
                    .to_string(),
            ),
        ],
    );
    let plain = text(&run_in(&["scan"], &dir));
    std::fs::remove_dir_all(dir).unwrap();
    let line = |file: &str| {
        plain
            .lines()
            .find(|line| line.contains(file))
            .unwrap_or_default()
            .to_string()
    };
    assert!(line("src/dead.ts").ends_with("(unused)"), "{plain}");
    assert!(!line("src/live.ts").contains("(unused)"), "{plain}");
}

type Files = &'static [(&'static str, &'static str)];

/// `price` with a defaulted second parameter, in a file of its own, and a `checkout` that calls it
/// once for each of `calls`.
fn parameter_repo(name: &str, php: bool, calls: &[&str], files: Files) -> std::path::PathBuf {
    let called = |indent: &str| -> String {
        calls
            .iter()
            .map(|args| format!("{indent}price({args}),\n"))
            .collect()
    };
    let mut all: Vec<(&str, String)> = match php {
        true => vec![
            (
                "app/money.php",
                "<?php\n\nfunction price($amount, $currency = 'GBP')\n{\n    return $amount;\n}\n"
                    .to_string(),
            ),
            (
                "app/shop.php",
                format!(
                    "<?php\n\nfunction checkout()\n{{\n    return [\n{}    ];\n}}\n",
                    called("        ")
                ),
            ),
        ],
        false => vec![
            ("package.json", "{\"private\": true}\n".to_string()),
            (
                "src/money.ts",
                "export function price(amount: number, currency = 'GBP') {\n  return amount;\n}\n"
                    .to_string(),
            ),
            (
                "src/shop.ts",
                format!(
                    "import {{ price }} from './money';\n\nexport function checkout() {{\n  return [\n{}  ];\n}}\n",
                    called("    ")
                ),
            ),
        ],
    };
    all.extend(files.iter().map(|(path, text)| (*path, text.to_string())));
    unused_repo(name, &all)
}

fn parameters_of(dir: &std::path::Path) -> Vec<Value> {
    let output = run_in(&["unused", "--json"], dir);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let report: Value = serde_json::from_str(&text(&output)).unwrap();
    report["parameters"].as_array().unwrap().clone()
}

#[test]
fn unused_lists_a_parameter_every_call_fills_the_same_way() {
    let cases: [(&[&str], &str, Value); 5] = [
        (&["1", "2"], "never passed (2 calls)", Value::Null),
        (
            &["1, 'EUR'", "2, 'EUR'", "3, 'EUR'"],
            "always 'EUR' (3 calls)",
            serde_json::json!("'EUR'"),
        ),
        (
            &["1, true", "2, true", "3, true"],
            "always true (3 calls)",
            serde_json::json!("true"),
        ),
        (
            &["1, null", "2, null", "3, null"],
            "always null (3 calls)",
            serde_json::json!("null"),
        ),
        (
            &["1, -1", "2, -1", "3, -1"],
            "always -1 (3 calls)",
            serde_json::json!("-1"),
        ),
    ];
    for php in [true, false] {
        let (path, lines, parameter) = match php {
            true => ("app/money.php", (3, 6), "$currency"),
            false => ("src/money.ts", (1, 3), "currency"),
        };
        for (number, (calls, tail, value)) in cases.iter().enumerate() {
            let dir = parameter_repo(&format!("parameter-{php}-{number}"), php, calls, &[]);
            let output = run_in(&["unused"], &dir);
            let found = parameters_of(&dir);
            std::fs::remove_dir_all(dir).unwrap();
            let report = text(&output);
            let line = format!("{path}:{}-{} price {parameter} {tail}", lines.0, lines.1);
            assert!(
                report.contains("# 1 parameter gets the same value from every call in this repo: use it inside and drop the parameter.\n"),
                "{report}"
            );
            assert_eq!(
                report
                    .lines()
                    .filter(|l| l.contains(" price "))
                    .collect::<Vec<_>>(),
                [line.as_str()],
                "{report}"
            );
            assert_eq!(
                found,
                [serde_json::json!({
                    "path": path, "name": "price", "start": lines.0, "end": lines.1,
                    "parameter": parameter, "value": value, "calls": calls.len()
                })]
            );
        }
    }
}

#[test]
fn unused_lists_a_class_constant_every_call_passes() {
    let dir = parameter_repo(
        "parameter-constant",
        true,
        &["1, Currency::GBP", "2, Currency::GBP", "3, Currency::GBP"],
        &[],
    );
    let found = parameters_of(&dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(found[0]["value"], "Currency::GBP");
}

struct Quiet {
    label: &'static str,
    php: &'static [&'static str],
    ts: &'static [&'static str],
    php_files: Files,
    ts_files: Files,
}

const SAME: &[&str] = &["1", "2"];
const EUR: &[&str] = &["1, 'EUR'", "2, 'EUR'", "3, 'EUR'"];

const QUIET: [Quiet; 18] = [
    Quiet {
        label: "two calls pass the same value",
        php: &["1, 'EUR'", "2, 'EUR'"],
        ts: &["1, 'EUR'", "2, 'EUR'"],
        php_files: &[],
        ts_files: &[],
    },
    Quiet {
        label: "a third call passes another value",
        php: &["1, 'EUR'", "2, 'EUR'", "3, 'USD'"],
        ts: &["1, 'EUR'", "2, 'EUR'", "3, 'USD'"],
        php_files: &[],
        ts_files: &[],
    },
    Quiet {
        label: "one call",
        php: &["1"],
        ts: &["1"],
        php_files: &[],
        ts_files: &[],
    },
    Quiet {
        label: "one call omits it and another passes the default",
        php: &["1", "2, 'GBP'"],
        ts: &["1", "2, 'GBP'"],
        php_files: &[],
        ts_files: &[],
    },
    Quiet {
        label: "a variable",
        php: &["1, $c", "2, $c"],
        ts: &["1, c", "2, c"],
        php_files: &[],
        ts_files: &[],
    },
    Quiet {
        label: "an interpolated string",
        php: &["1, \"GBP $c\"", "2, \"GBP $c\""],
        ts: &["1, `GBP ${c}`", "2, `GBP ${c}`"],
        php_files: &[],
        ts_files: &[],
    },
    Quiet {
        label: "a literal longer than 40 bytes",
        php: &[
            "1, 'xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx'",
            "2, 'xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx'",
        ],
        ts: &[
            "1, 'xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx'",
            "2, 'xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx'",
        ],
        php_files: &[],
        ts_files: &[],
    },
    Quiet {
        label: "more arguments than parameters",
        php: &["1, 'EUR', 5", "2, 'EUR', 5"],
        ts: &["1, 'EUR', 5", "2, 'EUR', 5"],
        php_files: &[],
        ts_files: &[],
    },
    Quiet {
        label: "a spread or a first-class callable",
        php: &["...$args", "..."],
        ts: &["...args", "...args"],
        php_files: &[],
        ts_files: &[],
    },
    Quiet {
        label: "a named argument",
        php: &["1, currency: 'EUR'", "2, currency: 'EUR'"],
        ts: &["1, { currency: 'EUR' }", "2, { currency: 'EUR' }"],
        php_files: &[],
        ts_files: &[],
    },
    Quiet {
        label: "a constant that means another value in each class",
        php: &["1, self::CODE", "2, self::CODE"],
        ts: &["1, this.code", "2, this.code"],
        php_files: &[],
        ts_files: &[],
    },
    Quiet {
        label: "a callback by name",
        php: SAME,
        ts: SAME,
        php_files: &[("app/map.php", "<?php\n\narray_map('price', [1]);\n")],
        ts_files: &[(
            "src/map.ts",
            "import { price } from './money';\n[1].map(price);\n",
        )],
    },
    Quiet {
        label: "a template that calls it",
        php: EUR,
        ts: EUR,
        php_files: &[("resources/views/cart.blade.php", "{{ price(1, 'USD') }}\n")],
        ts_files: &[(
            "src/Cart.vue",
            "<template><p>{{ price(1, 'USD') }}</p></template>\n",
        )],
    },
    Quiet {
        label: "a test that calls it",
        php: EUR,
        ts: EUR,
        php_files: &[("tests/ShopTest.php", "<?php\n\nprice(1, 'USD');\n")],
        ts_files: &[(
            "src/shop.test.ts",
            "import { price } from './money';\nprice(1, 'USD');\n",
        )],
    },
    Quiet {
        label: "a generated file that calls it",
        php: EUR,
        ts: EUR,
        php_files: &[("app/Gen.php", "<?php\n// @generated\nprice(1, 'USD');\n")],
        ts_files: &[(
            "src/gen.ts",
            "// @generated\nimport { price } from './money';\nprice(1, 'USD');\n",
        )],
    },
    Quiet {
        label: "a name it is called by as a string",
        php: SAME,
        ts: SAME,
        php_files: &[("app/dyn.php", "<?php\n\n$name = 'price';\n$name(1);\n")],
        ts_files: &[("src/dyn.ts", "export const name = 'price';\n")],
    },
    Quiet {
        label: "a property spelt like it",
        php: SAME,
        ts: SAME,
        php_files: &[("resources/views/item.blade.php", "{{ $item->price }}\n")],
        ts_files: &[(
            "src/item.ts",
            "export const shown = (item: { price: number }) => item.price;\n",
        )],
    },
    Quiet {
        label: "a library",
        php: SAME,
        ts: SAME,
        php_files: &[(
            "composer.json",
            "{\"name\": \"acme/money\", \"type\": \"library\"}\n",
        )],
        ts_files: &[(
            "package.json",
            "{\"name\": \"money\", \"module\": \"src/money.ts\"}\n",
        )],
    },
];

#[test]
fn unused_leaves_a_parameter_alone_when_a_caller_differs_or_is_unseen() {
    for case in &QUIET {
        for php in [true, false] {
            let (calls, files) = match php {
                true => (case.php, case.php_files),
                false => (case.ts, case.ts_files),
            };
            let dir = parameter_repo("parameter-quiet", php, calls, files);
            let found = parameters_of(&dir);
            let report = text(&run_in(&["unused"], &dir));
            std::fs::remove_dir_all(dir).unwrap();
            assert!(
                found.is_empty() && !report.contains("same value"),
                "{} (php: {php}): {found:?}\n{report}",
                case.label
            );
        }
    }
}

#[test]
fn unused_leaves_overrides_and_declarations_without_bodies_alone() {
    let cases: [(&str, Files, Files); 4] = [
        (
            "an interface and its class",
            &[
                (
                    "app/Priced.php",
                    "<?php\n\ninterface Priced\n{\n    public function price($amount, $currency = 'GBP');\n}\n",
                ),
                (
                    "app/Money.php",
                    "<?php\n\nclass Money implements Priced\n{\n    public function price($amount, $currency = 'GBP')\n    {\n        return $amount;\n    }\n}\n",
                ),
            ],
            &[(
                "src/Money.ts",
                "export interface Priced {\n  price(amount: number, currency?: string): number;\n}\n",
            )],
        ),
        (
            "an abstract method",
            &[
                (
                    "app/Base.php",
                    "<?php\n\nabstract class Base\n{\n    abstract public function price($amount, $currency = 'GBP');\n}\n",
                ),
                (
                    "app/Money.php",
                    "<?php\n\nclass Money extends Base\n{\n    public function price($amount, $currency = 'GBP')\n    {\n        return $amount;\n    }\n}\n",
                ),
            ],
            &[(
                "src/Base.ts",
                "export abstract class Base {\n  abstract price(amount: number, currency?: string): number;\n}\n",
            )],
        ),
        (
            "an override",
            &[
                (
                    "app/Base.php",
                    "<?php\n\nclass Base\n{\n    public function price($amount, $currency = 'GBP')\n    {\n        return $amount;\n    }\n}\n",
                ),
                (
                    "app/Money.php",
                    "<?php\n\nclass Money extends Base\n{\n    public function price($amount, $currency = 'GBP')\n    {\n        return $amount + 1;\n    }\n}\n",
                ),
            ],
            &[(
                "src/Base.ts",
                "export class Base {\n  price(amount: number, currency = 'GBP') {\n    return amount;\n  }\n}\n",
            )],
        ),
        (
            "a trait and the class that uses it",
            &[
                (
                    "app/Prices.php",
                    "<?php\n\ntrait Prices\n{\n    public function price($amount, $currency = 'GBP')\n    {\n        return $amount;\n    }\n}\n",
                ),
                (
                    "app/Money.php",
                    "<?php\n\nclass Money\n{\n    use Prices;\n\n    public function price($amount, $currency = 'GBP')\n    {\n        return 1;\n    }\n}\n",
                ),
            ],
            &[(
                "src/overloaded.ts",
                "export function price(amount: number): number;\nexport function price(amount: number, currency: string): number;\nexport function price(amount: number, currency = 'GBP') {\n  return amount;\n}\n",
            )],
        ),
    ];
    for (label, php_files, ts_files) in cases {
        for php in [true, false] {
            let files = match php {
                true => php_files,
                false => ts_files,
            };
            let dir = parameter_repo("parameter-bodiless", php, SAME, files);
            let found = parameters_of(&dir);
            std::fs::remove_dir_all(dir).unwrap();
            assert!(found.is_empty(), "{label} (php: {php}): {found:?}");
        }
    }
}

#[test]
fn unused_leaves_constructors_and_promoted_parameters_alone() {
    let php: Files = &[(
        "app/Cart.php",
        "<?php\n\nclass Cart\n{\n    public function __construct(private string $currency = 'GBP')\n    {\n    }\n}\n\nfunction open()\n{\n    return [new Cart(), new Cart()];\n}\n",
    )];
    let ts: Files = &[(
        "src/Cart.ts",
        "export class Cart {\n  constructor(private currency = 'GBP') {}\n}\n\nexport const open = () => [new Cart(), new Cart()];\n",
    )];
    for (isphp, files) in [(true, php), (false, ts)] {
        let dir = parameter_repo("parameter-constructor", isphp, EUR, files);
        let found = parameters_of(&dir);
        std::fs::remove_dir_all(dir).unwrap();
        let names: Vec<&str> = found
            .iter()
            .map(|found| found["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["price"], "{found:?}");
    }
}

#[test]
fn unused_counts_this_self_static_and_nullsafe_calls() {
    let php = "<?php\n\nclass Money\n{\n    public function price($amount, $currency = 'GBP')\n    {\n        return $amount;\n    }\n\n    public function all($other)\n    {\n        return [$this->price(1), static::price(2), self::price(3), $other?->price(4)];\n    }\n}\n";
    let ts = "export class Money {\n  price(amount: number, currency = 'GBP') {\n    return amount;\n  }\n\n  all(other?: Money) {\n    return [this.price(1), other?.price(2), this.price(3)];\n  }\n}\n";
    for (isphp, path, source, name, calls) in [
        (true, "app/Money.php", php, "Money::price", 4),
        (false, "src/Money.ts", ts, "price", 3),
    ] {
        let mut files = vec![(path, source.to_string())];
        if !isphp {
            files.push(("package.json", "{\"private\": true}\n".to_string()));
        }
        let dir = unused_repo("parameter-receivers", &files);
        let found = parameters_of(&dir);
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0]["name"], name);
        assert_eq!(found[0]["calls"], calls);
    }
}

#[test]
fn unused_leaves_a_method_the_installed_framework_calls_alone() {
    let dir = unused_repo_of_methods(
        "parameter-framework",
        &with_framework(vec![
            (
                "app/BaseModel.php",
                class(
                    "use Illuminate\\Database\\Eloquent\\Model;\n\nclass BaseModel extends Model",
                    &[],
                ),
            ),
            (
                "app/Order.php",
                class(
                    "class Order extends BaseModel",
                    &[
                        method("public function resolveRouteBinding($value, $field = null)"),
                        method("public function recount($count, $step = 1)"),
                    ],
                ),
            ),
            (
                "app/shop.php",
                "<?php\n\nfunction shop(Order $order)\n{\n    $order->resolveRouteBinding(1);\n    $order->resolveRouteBinding(2);\n    $order->recount(1);\n    $order->recount(2);\n}\n".to_string(),
            ),
        ]),
    );
    let found = parameters_of(&dir);
    std::fs::remove_dir_all(dir).unwrap();
    let names: Vec<&str> = found
        .iter()
        .map(|found| found["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Order::recount"], "{found:?}");
}

#[test]
fn unused_items_are_unchanged_by_the_parameter_check() {
    for php in [true, false] {
        let items = |calls: &[&str]| {
            let dir = parameter_repo("parameter-items", php, calls, &[]);
            let report: Value =
                serde_json::from_str(&text(&run_in(&["unused", "--json"], &dir))).unwrap();
            std::fs::remove_dir_all(dir).unwrap();
            report["items"].clone()
        };
        assert_eq!(items(SAME), items(&["1, 'EUR'", "2, 'USD'"]), "php: {php}");
    }
}

#[test]
fn unused_leaves_an_export_alone_when_a_module_is_read_as_a_whole() {
    let dir = parameter_repo(
        "parameter-whole",
        false,
        SAME,
        &[(
            "src/all.ts",
            "import * as money from './money';\nexport const every = Object.values(money);\n",
        )],
    );
    let found = parameters_of(&dir);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn unused_parameters_follow_the_budget_and_sort_by_calls() {
    let php = [
        (
            "app/money.php",
            "<?php\n\nfunction tax($amount, $rate = 20)\n{\n    return $amount;\n}\n\nfunction price($amount, $currency = 'GBP')\n{\n    return $amount;\n}\n",
        ),
        (
            "app/shop.php",
            "<?php\n\nfunction checkout()\n{\n    tax(1);\n    tax(2);\n    price(1);\n    price(2);\n    price(3);\n    price(4);\n    price(5);\n}\n",
        ),
    ];
    let ts = [
        ("package.json", "{\"private\": true}\n"),
        (
            "src/money.ts",
            "export function tax(amount: number, rate = 20) {\n  return amount;\n}\n\nexport function price(amount: number, currency = 'GBP') {\n  return amount;\n}\n",
        ),
        (
            "src/shop.ts",
            "import { price, tax } from './money';\n\nexport function checkout() {\n  tax(1);\n  tax(2);\n  price(1);\n  price(2);\n  price(3);\n  price(4);\n  price(5);\n}\n",
        ),
    ];
    for (name, files) in [("php", php.to_vec()), ("ts", ts.to_vec())] {
        let files: Vec<(&str, String)> = files
            .into_iter()
            .map(|(path, contents)| (path, contents.to_string()))
            .collect();
        let dir = unused_repo(&format!("parameter-budget-{name}"), &files);
        let all = text(&run_in(&["unused"], &dir));
        let order: Vec<&str> = all
            .lines()
            .filter(|line| line.contains("never passed"))
            .map(|line| line.rsplit(" never passed ").next().unwrap())
            .collect();
        assert_eq!(order, ["(5 calls)", "(2 calls)"], "{all}");
        let kept = all.find("(5 calls)").unwrap() + "(5 calls)\n".len();
        let tight = text(&run_in(
            &["unused", "--budget", &(kept + 240).to_string()],
            &dir,
        ));
        std::fs::remove_dir_all(dir).unwrap();
        assert!(tight.contains("(5 calls)"), "{tight}");
        assert!(!tight.contains("(2 calls)"), "{tight}");
        assert!(
            tight.ends_with("# omitted 1 parameter; use --all or a larger --budget\n"),
            "{tight}"
        );
    }
}

#[test]
fn unused_leaves_alone_a_parameter_name_that_many_functions_share() {
    let function = |php: bool, at: usize| match php {
        true => format!(
            "function f{at}($x, $meta = null)\n{{\n    return $x;\n}}\n\nf{at}(1);\nf{at}(2);\n"
        ),
        false => format!(
            "function f{at}(x: number, meta = null) {{\n  return x;\n}}\n\nf{at}(1);\nf{at}(2);\n"
        ),
    };
    for php in [true, false] {
        for (functions, listed) in [(3, 3), (4, 0)] {
            let all: String = (0..functions).map(|at| function(php, at)).collect();
            let (path, source) = match php {
                true => ("app/all.php", format!("<?php\n\n{all}")),
                false => ("src/all.ts", all),
            };
            let mut files = vec![(path, source)];
            if !php {
                files.push(("package.json", "{\"private\": true}\n".to_string()));
            }
            let dir = unused_repo("parameter-convention", &files);
            let found = parameters_of(&dir);
            std::fs::remove_dir_all(dir).unwrap();
            assert_eq!(
                found.len(),
                listed,
                "php: {php}, {functions} functions: {found:?}"
            );
        }
    }
}

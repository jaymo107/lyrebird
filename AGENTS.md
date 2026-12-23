# Lyrebird

A Rust command-line tool that finds similar and duplicated code.

**The goal, and the yardstick for every judgement:** find code that can be safely deleted, or that is duplicated or semantically similar, so AI agents can refactor a codebase and make it less complex and simpler. Merging is not automatically simpler: a suggestion only counts if the result is shorter and at least as easy to read.

- Branches add complexity, so prefer changes that remove conditions.
- Extract only the parts that are the same, and leave the differences with the caller as content, values or functions. Never add a flag or branch to make copies fit.
- Never change generated code.
- Follow the conventions of the project and its framework.

`README.md` covers usage; `docs/plan.md` covers the design, the measurements behind it and what comes next. Read the plan before changing how matching works.

## Commands

```sh
cargo build --release
cargo test
cargo test levels_are_cumulative     # one test
cargo clippy --all-targets
cargo fmt
cargo kani                           # proofs of the line arithmetic (needs kani-verifier)
```

All four checks must be clean before you finish: build, test, clippy, `cargo fmt --check`. Also `cargo kani` if you touched line arithmetic.

## How it fits together

`main.rs` finds files, parses them on several threads and runs the commands. The data then flows one way:

- `language.rs`: the connector. Lists which syntax nodes are functions, blocks, variables, literals and names. Everything language-specific belongs here and nowhere else. `language/vue.rs` holds the two Vue connectors, script and template, which blank out the other half so line numbers stay right. `language/php.rs` reads classes and their methods. `language/exports.rs` reads what a TypeScript or JavaScript file exports and imports, and whether a `package.json` is for a published package.
- `unit.rs`: turns source into functions and blocks of statements, each as hashed tokens in two views: shape (names blanked) and names (kept).
- `matching.rs`: weighs shared runs of tokens by rarity, decides exact / similar / related, and groups the results. Also finds repeated runs of statements.
- `traits.rs`: prices identical methods as one trait, when that is safe.
- `changed.rs`: `check --changed`. Reads the git diff, finds the functions you changed and which similar functions still have the old code.
- `component.rs`: prices a template match as a new component, and folds template and script groups in the same files into one.
- `unused.rs`: `unused`. Counts each declared name in every text file Git lists, and reports those written once. `language/php/unused.rs` says what is declared and what may be called without being named.
- `report.rs`: ranks groups, drops repeats, writes text and JSON, compares reports.

Functions with the same shape are collapsed into one class before any comparing. That, plus an index of which classes contain each run, is what keeps large codebases fast. Never compare every function with every other. Templates and code have their own matchers, so that one never changes how rare the other looks.

## Rules

- A change to what a command does, or the order of its steps, updates its diagram under "How it works" and its section in `README.md`, in the same change.
- No AI calls and no network access in the tool.
- Same input, same output, byte for byte. Sort anything that came out of a `HashMap`.
- Text output is read by agents and costs them tokens, so every line has to earn its place.
- Results go to stdout, warnings and errors to stderr. Exit codes: 0 fine, 1 `--fail` matched, 2 could not run.
- No new crate for what a few lines of std can do. No trait with one implementation.
- Write the failing test first. Tests in `tests/cli.rs` drive the built binary against `tests/fixtures/php`, or small files they write themselves.
- `.claude/skills/rust-review/SKILL.md` is the review checklist. It is plain Markdown, so use it whichever agent you are.

## Changing how things match

Passing tests is not enough. Measure before and after on real code:

0. Quick check: `bench/run.py --quick <old binary> <new binary>` (build the old one from `main` first), then the same without `--quick` before you finish. It fetches pinned public projects into `~/.cache/lyrebird-bench` (`BENCH_CACHE` moves it; about 4.5 GB; safe to start several runs at once; local only, no CI job), then prints groups that moved, planted-copy recall per edit, whether the frozen real merges are still found and which known misses are still missed. Warm, the quick tier takes about half a minute and the full one about two; from an empty cache the full one takes about four. Exit 0: nothing got worse. Exit 1: recall dropped or a merge went missing. Exit 2: it could not run. It needs `php` and `composer` (it installs `nikic/php-parser` into the cache). `bench/projects.tsv` pins the commits and says which tier each project is in; `bench/run.py --freeze <binary>` keeps only the merges that binary finds, and every known miss. It does not replace steps 1 to 5 for a change that is meant to find more.
   It also prints how many of the top `scan` groups per project are worth acting on, and whether the `(unused)` marks are right, against the AI labels in `bench/labels.json`. These never change the exit code. To label what it lists as unread, follow `bench/LABELS.md`. `python3 bench/test_run.py` tests the benchmark itself.
   A refactor the tool should find but misses goes in `bench/merges.json` with `"miss": "<pattern>"`; the run says when it starts being found.

1. `spike/plant.php` copies real functions from a codebase and edits them in known ways. It needs the path to an autoloader that includes `nikic/php-parser`.
2. `spike/recall.sh <planted dir> target/release/lyrebird scan --all` shows how many copies are still found.
3. `spike/plant_vue.py` is the same for Vue templates and `spike/plant_ts.py` for TypeScript. Score them with the same `recall.sh`; `bench/run.py --recall <binary>` does all three on the benchmark projects.
4. `spike/compare_builds.py <old binary> <new binary> <dir>...` lists groups lost, added or reordered. Code groups should not change when you work on templates.
5. Read a sample of real groups by hand, because finding more copies is easy if you also accept more noise.
6. If you touch what is called a trait move, `spike/apply_traits.py` makes every suggested move on a throwaway copy of an app, so its tests and static analysis can judge the advice.
7. `spike/corpus.py` fetches a fixed set of real projects (`spike/corpus.json`), then runs or compares builds over them and prints only what differs.
8. `bench/yield.py <binary>`, weekly or on demand, applies trait moves to Snipe-IT and deletes `unused` methods from Koel, then runs their tests and PHPStan in Docker to say what broke. `python3 bench/test_yield.py` tests it.
9. `spike/sample.py` samples `unused` results to read by hand and keeps the verdicts in `spike/verdicts.tsv`, so a later build is scored without reading them again.
10. `spike/history.py` replays project histories: whether `check --changed` named the copy a later commit had to edit, and estimated lines against what real merges removed.

Tune on one set of codebases and check on another. `docs/plan.md` has the figures to beat.

## Adding a language

Add an entry to the list in `language.rs`, then tests. If you need to change another file, the connector is missing something: extend `Language` instead of special-casing. In Python, as in TypeScript, variables and called functions share one node type: use `called` to tell them apart.

## Hard rule: public sources only

No exceptions. Everything in this repository (code, fixtures, docs, figures, commit messages, branch names and pull request text) comes from public projects or is written from scratch. Test and measure on public projects only. Never name, quote or describe any other codebase.

`private/` is ignored by Git. Never commit it or copy from it into tracked files.

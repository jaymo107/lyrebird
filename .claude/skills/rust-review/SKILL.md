---
name: rust-review
description: Use when writing or reviewing Rust in this repo. Project rules for the lyrebird CLI - errors, exit codes, output, connectors, performance and tests.
---

# Rust review for Lyrebird

Run `cargo fmt --check`, `cargo clippy --all-targets` and `cargo test` first. Then check what they cannot.

## Errors
- Is the failure expected or a bug? Expected (missing path, unreadable or non-UTF-8 file, bad report JSON): a one-line message on stderr and a non-zero exit, never a panic. Bug: `expect("why this holds")`, never a bare `unwrap`.
- One unreadable file must not stop a scan. Warn on stderr and carry on; never skip it silently.

## Command line
- Results go to stdout, everything else to stderr, so output can be piped and `--json` is always valid JSON.
- Exit codes: 0 fine, 1 `--fail` found a match, 2 the tool could not run. CI must be able to tell 1 from 2.
- Same input, same output: never let `HashMap` order or thread timing reach the report. `compare` and baselines depend on it.
- Text output is read by agents and costs tokens. Every line has to earn its place.

## Connectors
- Nothing language-specific outside `language.rs`: no node kinds, keywords or directory names elsewhere.

## Performance
- Measure in release mode on a large repo before and after. Algorithm first, then allocation.
- Watch for anything quadratic in functions, runs or group members.
- A `clone` in a hot loop needs a reason. Elsewhere, prefer the clearer code.

## Simplicity
- No new crate for what a few lines of std can do. No trait with one implementation.
- Functions over about 50 lines usually do two jobs.

## Tests
- Drive the binary with PHP fixtures. Test our behaviour, not tree-sitter or clap.
- Matching changes also need `spike/recall.sh` before and after: recall on planted copies, and a hand-read sample of groups for accuracy.

Adapted for this project from the CLI, error-handling, performance and anti-pattern skills in https://github.com/actionbook/rust-skills (MIT).

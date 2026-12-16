# Lyrebird: findings and plan

Status: the Rust version works and is reviewed. Results on public projects are in the [README](../README.md#results-on-public-code).

## Figures to beat

`spike/plant.php` edits copies of up to 300 real functions per app; the score is how many originals are still found. `spike/recall.sh` runs it. Monica was used for tuning, Firefly III was not.

| Edit | First prototype, Monica | Now, Monica | Now, Firefly III |
|---|---|---|---|
| variables and literals renamed | 97% | 97% | 97% |
| property names changed | 44% | 90% | 98% |
| method names changed | 19% | 89% | 97% |
| class names changed | 44% | 91% | 98% |
| one line added | 86% | 89% | 94% |
| three lines added | 53% | 87% | 91% |
| one statement removed | 45% | 70% | 77% |
| two statements swapped | 70% | 84% | 90% |
| pasted into a bigger function | 15% | 99% | 99% |

**Drifted copies.** Real copies change in several ways at once, so these combine edits. Light: variables and literals renamed, one line added. Medium: also method names changed, one statement removed. Heavy: also property and class names changed, another line added, two statements swapped.

| Drift | Monica, `similar` | Monica, `related` | Firefly III, `similar` | Firefly III, `related` |
|---|---|---|---|---|
| light | 89% | 89% | 94% | 94% |
| medium | 68% | 75% | 79% | 83% |
| heavy | 59% | 69% | 69% | 77% |

Most misses at medium and heavy are small functions (under 60 tokens), which carry too little evidence. The extra matches `related` adds are weaker, so they are a separate, lower tier.

**Agents need a way to page.** In a test, one agent tried three times to read past the first page of `scan` and could not.

**`check --changed`.** Replay of real history since mid-2023. "Repeated edits" are the same edit made later to a file that already had the old code. "Strong" means the old line was found.

| Project | Repeated edits named (strong) | Of 200 ordinary commits: any output (strong) |
|---|---|---|
| Snipe-IT | 79 of 193 (76) | 24% (13%) |
| Firefly III | 51 of 272 (46) | 29% (11%) |
| Nextcloud apps | 15 of 134 (12) | 20% (4%) |
| Laravel framework | 4 of 58 (4) | 8% (2%) |
| BookStack | 1 of 14 (1) | 14% (5%) |
| Koel | 0 of 17 (0) | 19% (3%) |

Showing every weak match instead of at most two raised Snipe-IT to 90 caught, but output to 32% of commits. Repeated edits include clean-ups as well as fixes, and many are not in similar functions, so the catch rate understates how it does on copied code.

## What the prototype taught

1. **Near matching: overlapping token runs, not hashed subtrees.** Size-weighted subtree hashes found zero near matches in every app tried, because one edit changes every ancestor's hash. Runs of 5 tokens work.
2. **Compare twice: once with every name blanked (shape), once with names kept.** Keeping names only missed 60-80% of copies whose method, property or class names changed, which is the main target. Rare code counts for more than boilerplate (IDF weighting), which is what stops shape-only matches being noise.
3. **Repeated blocks matter as much as functions.** A short block copied into dozens of functions is invisible when only whole functions are compared.
4. **Compact text for agents, JSON for saving and comparing.** Cap members per group (Monica has a 64-member group), full list on request.
5. **A group needs every member close to every other**, so chains of "a bit similar" cannot snowball.
6. **Rust is for single-binary and multi-language reasons, not speed.** The PHP spike is already fast enough.

## Design

    files -> parse (tree-sitter) -> functions + statement runs -> shape tokens / name tokens -> match -> groups -> text / JSON

One binary, used everywhere: by hand, by agents, on a cron, in CI.

    lyrebird scan [path] [--only app/Actions] [--budget 8000] [--all] [--json]   what is duplicated here?
    lyrebird check <file>... [--root .] [--fail]                                 is there already something like this?
    lyrebird check --changed[=BASE] [--root .] [--fail]                          which copies did I not change?
    lyrebird compare before.json after.json                                      did it go down? (totals only)

- `check` is the one agents run while writing code. `--fail` exits 1 when there is a match, for CI and hooks.
- `check --changed` compares with the old contents of changed files, so a copy is still recognised after a big edit. A match is strong when it has every line the edit removed (names and values kept, variables blanked), or for a pure insertion the same two neighbouring lines. Comment, layout and variable-name edits are ignored. `--fail` only counts strong matches.
- `scan` ranks by lines a merge would save. Passages: repeated lines, minus 4 for the new function and 1 per call, or 5 per call when the passage can return early, because every caller must then check and return. Functions: repeated lines x similarity, minus 3 per copy unless the structure is identical. The costs are estimates, checked by reading groups in a private Laravel app, Monica and Firefly III. About a quarter to a third of groups save nothing; text output only counts them. `related` groups are not hidden for saving nothing. Leaving a passage with `continue` or `break` is not counted as an early return, so those savings read high: 5 of 713 passages in the same three projects.
- `compare` refuses reports from different versions, because what counts as removable can change.
- `scan` stops at the budget (characters), then says how many groups were left out.

Matching rules:

1. **Functions.** Runs of 8 shape tokens and 5 name tokens, each weighted log2(1 + functions / functions containing it). Match when shared weight >= 20 x log2(1 + functions) and either view's overlap >= 0.5.
2. **Contained** (`check` only). Shared weight / smaller function's weight >= 0.7.
   **Strictness.** `--level exact|similar|related`, default `similar`. Each level includes the ones before it. `exact`: same shape, only names or values differ (statement runs qualify). `similar`: the limits above. `related`: 0.3 and 0.5, labelled as weaker, ordered by shared evidence, listed last. The output always says how many more groups the next level would add, so nothing is hidden silently. `--fail` uses the chosen level.
3. **Single-statement bodies** match on the names view only.
4. **Statement runs.** 1 to 10 consecutive statements in one block, hashed. Same names: 20+ tokens, 3+ copies. Same shape: 50+ tokens, 2+ copies. Dropped when a longer run or a function group already covers every copy.
5. **Groups** need every member close to every other.

```rust
struct Language {            // a connector is data, not behaviour
    grammar: tree_sitter::Language,
    extensions: &'static [&'static str],
    functions: &'static [&'static str],
    blocks: &'static [&'static str],      // nodes whose children are statements
    variables: &'static [&'static str],
    literals: &'static [&'static str],
    names: &'static [&'static str],
    ignored: &'static [&'static str],     // comments, attributes, imports
    returns: &'static [&'static str],
    closures: &'static [&'static str],    // a return inside one does not leave the passage
    called: &'static [ChildOf],           // (parent, field) where a variable is really a name
    named_by: &'static [ChildOf],         // (parent, field) that names a function held in a variable
    skipped_files: &'static [&'static str],
    minified_line: Option<usize>,         // skip files whose average line is longer: committed build output
    embedded_in: Option<(&'static str, &'static str)>, // <script> in Vue; the rest is blanked so lines stay right
}
```

    src/main.rs  language.rs  unit.rs  matching.rs  changed.rs  report.rs    tests/fixtures/php/

Crates: tree-sitter, tree-sitter-php, tree-sitter-typescript, clap, serde, serde_json, ignore (respects .gitignore). No infrastructure, no AI calls.

**Connector boundary.** Everything language-specific lives in `language.rs`; matching, grouping and reports never know which language they are reading. Connectors that share an `id` are compared with each other, and no others.

TypeScript, JavaScript and Vue scripts share one token space, so a copy moved between them is found. What the second language settled:
- Variables and called functions share one node kind (`identifier`), so `called` looks at the parent. Python will need the same.
- The PHP thresholds carry over. Planted copies, up to 300 functions per app, cut out and edited as text rather than with a parser, so not directly comparable with the PHP table:

| Edit | Private Vue app | Koel |
|---|---|---|
| drift medium | 83% | 75% |
| method names changed | 90% | 87% |
| one line added | 91% | 85% |
| one statement removed | 91% | 89% |
| pasted into bigger function | 79% | 80% |
| renamed variables | 98% | 95% |
| three lines added | 91% | 85% |
| two statements swapped | 91% | 93% |

Functions nested inside each other never match. Before that rule, a composable matched its own callbacks.

JSX inside a Vue script (`lang="tsx"`) is not understood: those functions are missed, and only the passages around them are compared.

Known TypeScript noise: runs of unrelated constants (`const A = 1; const B = 2;`) share a shape and can rank mid-list. One visible group in each app.

Frameworks: rarity weighting already plays down each repo's own boilerplate. Add framework tuning only where measurements show noise it does not handle.

Known limits: same behaviour written differently is not found (needs embeddings, left out). Very short functions carry too little evidence.

## Next

1. Paging: `scan --from 22` continues where the last page stopped.
2. Agent-in-the-loop test: does an agent adding a feature reuse more code when it has `check`?
3. Python connector. Check: no changes outside `language.rs` and tests.
4. A proper planter for TypeScript, so its recall can be compared with PHP's.

Later, all without AI:
- **Roll-ups.** Classes or folders that share several groups, shown as one line (`Actions/Orders <-> Actions/Refunds: 6 groups`), so related findings read as one refactor. Built from the groups, not a separate folder-level match, which would miss duplicates across folders.
- **Dismissals.** A way to mark a group "leave this alone" so it stops returning to the top.

Left out for now: AI filtering of results, embeddings, caching, CI templates, visual map.

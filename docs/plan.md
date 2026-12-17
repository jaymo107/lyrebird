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

## Trait moves

Identical methods used to be priced badly. Small ones are under the matcher's evidence floor, so they showed only as repeated statements or not at all, and whole-function groups were charged nothing for what has to replace the copies.

A move is only suggested when the copies have the same visibility and static-ness, resolve class names to the same imports, get no method of that name from another trait, and are not constructors, empty, or Eloquent relationships (including `$this->x()` where `x` is one). Moving into the parent class was tried and dropped: it gives the method to every other subclass, which broke a page in Snipe-IT.

`spike/apply_traits.py` made every suggested move on throwaway copies, and each app's own checks were run before and after:

| Project | Methods moved | Old estimate, same code | New estimate | Lines removed | Checks, new failures | Moved methods the tests ran |
|---|---:|---:|---:|---:|---|---:|
| Monica | 89 | 743 | 2,441 | 2,461 | PHPUnit: 0 | 89 |
| Snipe-IT | 125 | 408 | 2,022 | 2,974 | PHPUnit, PHPStan: 0 | 64 |
| Firefly III | 40 | 167 | 791 | 978 | PHPUnit, PHPStan, ESLint: 0 | 1 |
| Koel | 9 | 4 | 67 | 33 | PHPUnit, PHPStan, vue-tsc, Vitest: 0 | 9 |
| BookStack | 4 | 21 | 12 | 12 | PHPUnit, PHPStan, Jest, ESLint, tsc: 0 | 4 |

Every class and trait touched also loads, which is where a name clash would be fatal. Pixelfed (49 methods) was only checked for syntax. Lines removed include the doc comments that go with each method, which the estimate does not count.

- A green run proves only the methods the tests ran, so anyone applying a suggestion should still run static analysis.
- Where the trait file goes is not the tool's advice. In `app/Features` it broke Monica, because Laravel Pennant loads every file there as a feature. A `Concerns` subfolder is safe.
- A trait saving under five lines is not suggested. Some that remain are still trivial (`return true` in many classes, a one-line getter); they are correct and rank near the bottom.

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
- Identical PHP methods are priced as a trait instead: the repeated lines, minus 8 for the trait file, 1 per class for its `use`, and 1 per class in another namespace for the import. Methods held by the same classes share one trait. This replaces the groups made of the same code, and when a trait would save under five lines (the same floor as templates) they save nothing. See "Trait moves" below.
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
    markup: bool,                         // priced as a component, not a function
    headers: &'static [&'static str],     // tags: part of an element, not one of its children
    fixed: &'static [&'static str],       // names the shape keeps: tags and attributes
    slots: &'static [&'static str],       // attributes that tie an element to its parent
    prepare: fn(&[u8]) -> Cow<[u8]>,      // blanks the other half of a Vue file so lines stay right
    imports: fn(&str) -> Vec<Import>,     // what a merge could take along
    reads: fn(&str, &[Import]) -> Reads,  // page state a piece of markup uses, which become props
    traits: Option<ReadClasses>,          // classes and methods, where methods can be shared by a trait
}
```

    src/main.rs  language.rs  language/php.rs  language/vue.rs  unit.rs  matching.rs  component.rs  traits.rs  changed.rs  report.rs    tests/fixtures/php/

Crates: tree-sitter, tree-sitter-php, tree-sitter-typescript, tree-sitter-html, clap, serde, serde_json, ignore (respects .gitignore). No infrastructure, no AI calls.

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

**Vue templates.** Parsed with tree-sitter-html after hiding what it would misread: component names that HTML treats as void or closes early (`<Link>`, `<Option>`), and `<` and `&` inside text and `{{ }}`. Every replacement has the same length, so positions hold. Design choices that came from measurement:
- Templates have their own matcher and rarity weights. Sharing them would change which functions match.
- Tag and attribute names stay in the shape; values and text are the names. Closing tags count, otherwise blocks nested differently look identical.
- An `<svg>` is one token. Icons otherwise match each other.
- Cost of a merge: the new file, props (page state it reads, plus what differs between copies), an import and a tag per use. Common tags line up by chance, so only stretches of eight or more neighbours count as shared. The saving is multiplied by the similarity, and under five lines counts as none: of 25 such groups read by hand, none was worth merging.

Planted copies of blocks with 12 or more tags and attributes, up to 300 per app. "Tuned" and "held back" give the range over the projects in that set (one private app and Koel; GitLab, Nextcloud, Pixelfed, VitePress, Jetstream and two private apps):

| Edit | Target | Tuned (2) | Held back (7) |
|---|---|---|---|
| text and values changed | 95% | 96-99% | 96-100% |
| class lists changed | 95% | 99% | 94-100% |
| one attribute added | 90% | 95-98% | 88-99% |
| one attribute removed | 90% | 93-95% | 86-98% |
| one element added | 90% | 95-98% | 88-99% |
| one element removed | 75% | 90-91% | 83-97% |
| wrapped in an element | 85% | 94-98% | 86-98% |
| two siblings swapped | 85% | 95-96% | 75-98% |
| pasted into a bigger template | 80% | 98-99% | 97-100% |
| several at once | 75% | 83-84% | 66-89% |

The lows are Jetstream, which has only 36 blocks. Without the size limit, recall is 55-91%.

Precision, 64 listed groups read by hand in eight projects: 19 worth merging, 43 real copies not worth it, 2 coincidences. The target was 60% worth merging, so this misses it; the coincidence target (15%) is met. Above 30 lines, 12 of 23 were worth merging. The formula above was chosen using these labels, so expect a little worse on new projects.

Estimates against 24 real merges: about 1,900 lines estimated, 2,450 deleted, 9 within 30%. Most miss low, because a merge often takes more script with it than the part that matched.

`check --changed` on real history: "repeated edits" are template lines changed the same way later in a file that already had the old line. Ordinary commits are the last 200 that touched a template (48 in the third app).

| Project | Repeated edits named, scripts only | With templates | Ordinary commits with output, scripts only | With templates |
|---|---|---|---|---|
| Private Vue app A | 0 of 39 | 15 of 39 | 11% | 42% |
| Private Vue app B | 1 of 30 | 16 of 30 | 4% | 41% |
| Private Vue app C | none | none | 6% | 27% |
| Koel | 0 of 5 | 0 of 5 | 7% | 17% |

Half the output is five lines or fewer. One it would have caught: a missing null check on a page image, fixed in one post preview and 47 days later in its copy.

Tried and left out: **flagging the copy that lacks something the others have** (an attribute, a condition). Ten flags over seven projects, one worth a look, against a target of six in ten. The differences were nearly all deliberate, and it missed the one known case.

Scan time with templates is 1.0 to 3 times scripts alone, and 2.5 seconds at most (GitLab's frontend, 375 MB). The target was twice; Pixelfed (0.9s) and two others miss it, because their templates are larger than their scripts.

Known TypeScript noise: runs of unrelated constants (`const A = 1; const B = 2;`) share a shape and can rank mid-list. One visible group in each app.

Frameworks: rarity weighting already plays down each repo's own boilerplate. Add framework tuning only where measurements show noise it does not handle.

Known limits: same behaviour written differently is not found (needs embeddings, left out). Very short functions carry too little evidence.

## Next

1. Paging: `scan --from 22` continues where the last page stopped.
2. Agent-in-the-loop test: does an agent adding a feature reuse more code when it has `check`?
3. Python connector. Check: no changes outside `language.rs` and tests.
4. A proper planter for TypeScript, so its recall can be compared with PHP's.
5. A repeatable benchmark over pinned public projects: planted copies, hand labels and real merges, compared between two builds, so a change to matching shows at once whether it helped.

Later, all without AI:
- **Roll-ups.** Classes or folders that share several groups, shown as one line (`Actions/Orders <-> Actions/Refunds: 6 groups`), so related findings read as one refactor. Built from the groups, not a separate folder-level match, which would miss duplicates across folders.
- **Dismissals.** A way to mark a group "leave this alone" so it stops returning to the top.

Left out for now: AI filtering of results, embeddings, caching, CI templates, visual map.

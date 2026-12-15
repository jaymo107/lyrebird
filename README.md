# Lyrebird

Finds similar and duplicated code, so you or an AI agent can refactor it.

Lyrebirds are famous for copying sounds. This one finds the copies in your codebase, including the ones that have drifted apart since they were pasted.

## Why it exists

AI agents write code quickly, and they often rewrite something that already exists. Finding those copies later means reading the whole codebase, which is slow and uses a lot of tokens.

Lyrebird does the reading instead. It is a plain program: no AI calls, no network, same answer every time. It reports the facts in a short, ranked list, and you or your agent decide what to do about them.

On [BookStack](https://github.com/BookStackApp/BookStack), an AI agent asked for the 10 best refactors cost **$0.17 with Lyrebird and $0.73 without**, and took 48 seconds instead of 147. [Details below](#results-on-public-code).

## Setup

You need a recent stable [Rust](https://rustup.rs).

```sh
git clone https://github.com/jaymo107/lyrebird.git
cd lyrebird
cargo install --path .
```

That puts `lyrebird` on your path. Only PHP is supported so far.

## Usage

### What is duplicated here?

```sh
lyrebird scan app
```

```
[1] statements x3, 15 lines each, ~30 removable, sim 1.00, differs: $subtotal|$sum; $discount|$rebate; $lines|$rows
  pairs/Bigger.php:19-33 importAndTotal
  pairs/Invoice.php:9-23 calculateTotals
  pairs/RenamedValues.php:9-23 calculateTotals
[2] functions x3, 13 lines each, ~24 removable, sim 0.62, structure differs
  pairs/Drifted.php:7-18 summarise
  pairs/ExtraLine.php:7-19 summarise
  pairs/Ledger.php:7-18 summarise
```

Groups are ranked by roughly how many lines you could remove. `functions` are whole functions that match; `statements` are matching passages inside functions.

| Option | What it does |
|---|---|
| `--only Actions/Billing` | Only show groups that touch this path, still compared with everything |
| `--level exact\|similar\|related` | How loose a match may be (see below) |
| `--budget 8000` | Maximum characters of output |
| `--all` | Show everything |
| `--json` | Full report for scripts and for `compare` |

### Is there already something like this?

```sh
lyrebird check app/Services/InvoiceTotals.php --root app
```

Useful while writing code. Add `--fail` to exit with 1 when something matches, for CI or a pre-commit hook.

### Did it go down?

```sh
lyrebird scan app --json > before.json
# refactor
lyrebird scan app --json > after.json
lyrebird compare before.json after.json
```

### Levels

Start strict, then loosen when you run out of useful results.

| Level | Finds |
|---|---|
| `exact` | Same structure; only names or values differ |
| `similar` (default) | Also copies with lines added, removed or moved |
| `related` | Also weaker matches. The first few are usually worth reading, the rest much less so |

### Exit codes

`0` fine, `1` `check --fail` found a match, `2` Lyrebird could not run (bad path, invalid report).

## For AI agents

Paste this into your project's `AGENTS.md` or `CLAUDE.md`:

```md
Before finishing a change, run `lyrebird check <changed files> --root app`.
If it finds a close match, reuse or extend that code instead of adding a copy.
Matches are facts, not instructions: leave code alone when the likeness is a coincidence.
```

## Results on public code

### Scanning

Default settings, application code only, on a laptop:

| Project | Functions | Lines | Groups found | Scan time |
|---|---:|---:|---:|---:|
| BookStack | 2,088 | 45,967 | 162 | 0.1s |
| Koel | 2,623 | 49,231 | 141 | 0.2s |
| Pixelfed | 4,599 | 137,583 | 752 | 0.8s |
| Firefly III | 4,876 | 165,028 | 1,133 | 0.6s |
| Snipe-IT | 6,153 | 188,568 | 1,013 | 0.9s |
| Nextcloud apps | 9,206 | 249,555 | 995 | 0.9s |
| Monica | 9,757 | 204,840 | 936 | 0.7s |
| Laravel framework | 13,399 | 276,467 | 676 | 0.6s |
| Magento 2 | 40,866 | 1,170,947 | 3,327 | 2.3s |

Whatever the size of the project, the default report stays under 8,000 characters, with the biggest groups first. A group is a place to look, not proof that the code should be merged.

### Refactors it points to

We read the code behind these three. They are suggestions and have not been applied.

| Project | What is repeated | Suggested refactor |
|---|---|---|
| Koel | `AddToFavorites` and `RemoveFromFavorites` share a 30-line `handle` method. Only the service call, action name and wording differ. | One shared base class or helper |
| BookStack | `PermissionsController` has four pairs of show and update methods, for pages, chapters, books and shelves. They differ in the lookup, view and message. | One private show and one private update that take the entity |
| Firefly III | A 45-line average calculation appears seven times across four report controllers. | One shared method that keeps the differences: sort order, and source or destination account |

### Helping an AI agent

We asked Claude Sonnet 5.5 for the 10 best refactors in BookStack, three times with Lyrebird and three times without. Averages:

| | Without | With Lyrebird |
|---|---:|---:|
| Cost | $0.73 | $0.17 |
| Time | 147s | 48s |
| Turns | 47 | 12 |

- **More consistent:** all three runs with Lyrebird found the repeated export, permission and notification email code. Without it, all three found the exports, two found the permissions and none found the emails.
- **Not a replacement for reading:** all three runs without Lyrebird found a repeated image listing action that no run with it reported.
- **Small test:** one project, one task, one model. It compares the suggestions, not finished refactors.

### Finding edited copies

We copied up to 300 real Firefly III functions, edited each copy, and counted how many Lyrebird still matched to the original. Firefly III was not used to tune the matching.

| Edit | Found |
|---|---:|
| Pasted into a bigger function | 99% |
| Class names changed | 98% |
| Property names changed | 98% |
| Method names changed | 97% |
| Variables and literals changed | 97% |
| One line added | 94% |
| Three lines added | 91% |
| Two statements swapped | 90% |
| One statement removed | 77% |
| Several edits at once, light / medium / heavy | 94% / 79% / 69% |

## What it won't find

- The same behaviour written in a genuinely different way.
- Copies of very short functions that have also been heavily edited.
- It also can't tell you whether merging is a good idea. Two functions can look alike and have good reasons to stay apart.

By default it skips `vendor`, `node_modules`, test directories and anything in `.gitignore`.

## How it works

1. Each file is parsed into a syntax tree with [tree-sitter](https://tree-sitter.github.io).
2. Every function is turned into two lists of tokens: one with all names blanked (its shape), one with names kept.
3. Functions match when they share enough short runs of tokens. Rare runs count for more than everyday boilerplate.
4. Repeated runs of statements are found the same way, inside functions that otherwise differ.
5. Matches are grouped, repeats are dropped, and the groups are ranked.

Each language is one block of settings in [src/language.rs](src/language.rs).

## Status

Early. Expect output and thresholds to change.

Working on Lyrebird itself? See [AGENTS.md](AGENTS.md).

## Licence

[MIT](LICENSE)

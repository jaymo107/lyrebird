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

That puts `lyrebird` on your path. It reads PHP, TypeScript, JavaScript and Vue files, both script and template.

## Usage

### What is duplicated here?

```sh
lyrebird scan app
```

```
[1] statements x3, 15 lines each, ~23 removable, sim 1.00, differs: $subtotal|$sum; $discount|$rebate; $lines|$rows
  pairs/Bigger.php:19-33 importAndTotal
  pairs/Invoice.php:9-23 calculateTotals
  pairs/RenamedValues.php:9-23 calculateTotals
[2] functions x2, 15 lines each, ~15 removable, sim 1.00, differs: Consignment|Shipment; $consignment|$shipment; getWeight|mass
  pairs/Parcel.php:7-21 priceFor
  pairs/RenamedSymbols.php:7-21 costOf
[3] statements x2, 12 lines each, ~6 removable, sim 1.00, identical
  passage/Brew.php:9-20 execute
  passage/Craft.php:9-20 execute
```

Groups are ranked by roughly how many lines a merge would save, after the new function and its calls are added back. Groups that would save nothing are only counted; `--all` lists them. `functions` are whole functions that match; `statements` are matching passages inside functions.

Where functions differ in structure, only the statements every copy shares are counted, and the header names them: `same lines 7-14, 15-26 of the first copy`. A run of them does not count if it would need more than three values passed in or would have to hand back more than one variable, so nothing counted needs a flag or a branch. When no run counts, the header says `structure differs`.

PHP methods that are identical in several classes are priced as one trait that each of those classes uses, and methods held by the same classes go into the same trait. As with templates, a trait that would save fewer than five lines counts as saving nothing:

```
[9] functions x42, 6 lines each, ~182 removable, sim 1.00, identical, move into a trait used by 42 classes
```

It is only said when the syntax shows the move is safe: the copies have the same visibility and are all static or all not, their class names resolve to the same imports, no class already gets the method from a trait, and none is a constructor or an Eloquent relationship. It cannot see a framework that loads every file in a folder, so put the trait somewhere like a `Concerns` folder and run your tests and static analysis afterwards.

In Vue templates, `elements` are whole blocks that match and `siblings` are repeated neighbours inside blocks that otherwise differ. When the same files share both template and script, they are listed once as `components`, with the line range of each part:

```
[8] components x2, 154 lines each, ~120 removable, sim 1.00, template identical, script identical
  assets/components/presenter/PhotoAlbumPresenter.vue:1-92 <template>, 98-159 <script>
  assets/js/components/presenter/PhotoAlbumPresenter.vue:1-92 <template>, 98-159 <script>
```

The saving for a template takes off the cost of the new component: its file, its props, and an import and a tag wherever it is used. A template match that would save fewer than five lines counts as saving nothing.

| Option | What it does |
|---|---|
| `--only Actions/Billing` | Only show groups that touch this path, still compared with everything |
| `--level exact\|similar\|related` | How loose a match may be (see below) |
| `--budget 8000` | Maximum characters of output |
| `--all` | Show everything |
| `--json` | Full report for scripts and for `compare` |
| `--no-unused` | Do not mark copies that nothing refers to (below); saves the extra read |

### Is there already something like this?

```sh
lyrebird check app/Services/InvoiceTotals.php --root app
```

Useful while writing code. Add `--fail` to exit with 1 when something matches, for CI or a pre-commit hook.

### Did I miss a copy?

```sh
lyrebird check --changed --root app
```

Run it after a fix. For each function you changed, it lists similar functions you did not change that still have the old line. This is BookStack's fix for PHP 8.6, which changed `Page` but not `Chapter`:

```
Entities/Models/Page.php:118-129 getUrl
  unchanged similar 0.56 Entities/Models/Chapter.php:39-50 getUrl
    still has 43: urlencode($this->book_slug ?? $this->book->slug),
```

`still has` is a line you removed or replaced. `same code at` is where you added a line and the copy has none. If no copy has the old code, one or two similar functions are listed without a line; more than two are left out.

It compares your files with the last commit. Use `--changed=main` to compare with where your branch left `main`. It needs Git, and new files are not included. `--fail` exits with 1 when a copy still has the old code. Many copies are meant to differ, so treat it as a question to answer, not a rule to enforce.

### Is any of this unused?

```sh
lyrebird unused app
```

```
# lyrebird 0.4.0 unused /code/BookStack/app: 11 functions, ~69 lines that nothing in this repo refers to. Callers outside it are not checked.
Util/HtmlDocument.php:149-158 HtmlDocument::getNodeInnerHtml
Util/HtmlContentFilter.php:174-182 HtmlContentFilter::removeScriptsFromDocument
```

It lists PHP classes, traits, interfaces, enums, methods and functions whose name is written nowhere else in the repository, longest first. A class on the list includes its methods. It reads PHP only for now, and needs Git.

The check is generous on purpose. A mention in any file Git tracks or would add counts: code, tests, strings, Blade, YAML, JSON. `user-card`, `user_card` and `UserCard` are the same name, comments do not count, and the top-level `vendor/` folder is left out. It also leaves alone what something may call without naming it: accessors of a property, a getter a Twig template reads as a property, names a file builds from a string, classes built on anything else from a dependency, a method that shares a word with a trait its class uses which is not installed (`shouldBeSearchable` and `Searchable`), and folders such as `database/`, `config/` and `Listeners/`. For classes it also leaves alone commands, policies, tests, anything with an attribute, folders or namespaces the code searches, and families of classes that nothing names. If `vendor/` is installed, `unused` reads it, so a method the dependency declares counts as called and one it does not declare is listed; without it, a class built directly on a dependency is left alone.

**It is not a list of code that is safe to delete.** Plugins, modules and other repositories may call these, and Lyrebird cannot see them. Items under `lib/public`, `modules/` and `extensions/` are marked `(may be called from outside)`, and a Composer library gets a warning. With `vendor/` installed (or the folder `composer.json` names as `vendor-dir`) it reads that to learn what the frameworks call, so there is no list to go out of date; without it, anything built directly on an outside parent is left alone. Under your own base class, such as a `BaseModel`, a public method is left alone only if the rest of its name is read through `->` or `::` somewhere (`->onSale` for `scopeOnSale`, `->payment_label` for `getPaymentLabelAttribute`), has four letters or more, and is not the name of something the repository declares. A hook that another repository calls, or a route name built at run time, can still be listed although it is called. Check before you delete.

`scan` uses the same check, unless you pass `--no-unused`. When a PHP function in a group is one of these, its line ends in `(unused)` and the group gets one line, `nothing in this repo refers to 1 of 2: delete those, don't merge`, because merging code nobody calls is wasted work. It adds nothing for items marked `(may be called from outside)` or in a library, and it is skipped outside Git and when no group holds PHP. It reads the repository a second time, while the matching runs, and parses the `vendor/` packages your classes build on, so a default `scan` takes 1.1 to 1.9 times as long as with `--no-unused` without `vendor/`, and up to about 3 times with it. Use `--no-unused` where that matters.

`--budget`, `--all` and `--json` work as for `scan`.

### Did it go down?

```sh
lyrebird scan app --json > before.json
# refactor
lyrebird scan app --json > after.json
lyrebird compare before.json after.json
```

Both reports must come from the same version of Lyrebird (`lyrebird --version`) and the same level.

### Levels

Start strict, then loosen when you run out of useful results.

| Level | Finds |
|---|---|
| `exact` | Same structure; only names or values differ |
| `similar` (default) | Also copies with lines added, removed or moved |
| `related` | Also weaker matches. The first few are usually worth reading, the rest much less so |

### Exit codes

`0` fine, `1` `check --fail` found a match (with `--changed`, one that still has the old code), `2` Lyrebird could not run (bad path, invalid report, or `unused` outside Git).

## For AI agents

Paste this into your project's `AGENTS.md` or `CLAUDE.md`:

```md
Before finishing a change, run `lyrebird check <changed files> --root app`.
`exact` means the same code with different names: extend or call it instead of copying. `similar` and `related` are leads to read, not orders.
It compares code with code, so it will not find a helper that already does the job in different words. Search for those yourself.
After fixing a bug or changing behaviour, run `lyrebird check --changed --root app`, and update or consciously leave each copy it lists.
Matches are facts, not instructions: leave code alone when the likeness is a coincidence.
When merging, move only the identical parts and keep the differences in the callers. If it would need a new flag or branch, leave the copies.
Never edit generated code.
```

## Results on public code

### Scanning

Default settings, application code only, on a laptop:

| Project | Functions | Lines | Groups found | Scan time |
|---|---:|---:|---:|---:|
| BookStack | 2,088 | 45,967 | 167 | 0.1s |
| Koel | 2,623 | 49,231 | 146 | 0.2s |
| Pixelfed | 4,599 | 137,583 | 770 | 0.8s |
| Firefly III | 4,876 | 165,028 | 1,187 | 0.6s |
| Snipe-IT | 6,153 | 188,568 | 1,067 | 0.9s |
| Nextcloud apps | 9,206 | 249,555 | 1,012 | 0.9s |
| Monica | 9,757 | 204,840 | 980 | 0.7s |
| Laravel framework | 13,399 | 276,467 | 701 | 0.6s |
| Magento 2 | 40,866 | 1,170,947 | 3,370 | 2.3s |

Whatever the size of the project, the default report stays under 8,000 characters, with the biggest savings first. A group is a place to look, not proof that the code should be merged.

### Unused code

| Project | Methods and functions listed | Lines | Time |
|---|---:|---:|---:|
| BookStack | 10 | 62 | 0.6s |
| Koel | 2 | 8 | 0.5s |
| Monica | 9 | 47 | 2.6s |
| Firefly III | 23 | 320 | 0.7s |
| Snipe-IT | 33 | 328 | 2.9s |
| Pixelfed | 61 | 641 | 1.2s |
| Nextcloud server | 59 | 499 | 3.6s |

On eleven Laravel apps that played no part in the rules, 61 of 65 sampled items (94%) really were not referred to. Two earlier sets of ten apps scored 88% and 83% and were then used to fix the rules; apps that other repositories plug into do worst. That figure is for methods. For classes, on eight other Laravel apps, 33 of 35 listed (94%) were not referred to, but on nine apps that are not Laravel only about 58% were, so class listing is for Laravel apps for now. With `vendor/` read at run time, seven other apps scored 66%, and apps that third parties write plugins for (Craft, Concrete, Sylius components) do worst, because their public methods look unused. See [docs/plan.md](docs/plan.md#unused-code).

### Missed copies

We replayed the history of six public projects since mid-2023 and ran `check --changed` on each commit whose exact edit was made again later in another file. Four fixes it would have helped finish:

| Project | Fix | Copy it names | Fixed later by |
|---|---|---|---|
| Laravel | [Restore the queue after `Queue::fakeFor`](https://github.com/laravel/framework/pull/56165) | `Event::fakeFor` | 2 days, [#56189](https://github.com/laravel/framework/pull/56189) |
| Laravel | [Deprecation warning in `Contains`](https://github.com/laravel/framework/pull/59561) | `In` and `NotIn` | 1 day, [#59576](https://github.com/laravel/framework/pull/59576) |
| Laravel | [`has()` on one-of-many relations](https://github.com/laravel/framework/pull/61818) | `MorphOne` | 14 days, [#62043](https://github.com/laravel/framework/pull/62043) |
| Nextcloud | [Broken calendar activity](https://github.com/nextcloud/server/commit/cafe5ec5) | The address book version | 124 days, [acac415](https://github.com/nextcloud/server/commit/acac4151) |

It does not find them all. It named the other file for 150 of 688 repeated edits. Many of the rest were not in similar functions: type hints, constructor arguments, renames.

| Project | Repeated edits it named | Ordinary commits with any output | Usual length |
|---|---:|---:|---:|
| Snipe-IT | 79 of 193 | 24% | 3 lines |
| Firefly III | 51 of 272 | 29% | 3 lines |
| Nextcloud apps | 15 of 134 | 20% | 3 lines |
| Laravel framework | 4 of 58 | 8% | 2 lines |
| BookStack | 1 of 14 | 14% | 3 lines |
| Koel | 0 of 17 | 19% | 2 lines |

On most commits it says nothing.

### Refactors it points to

We read the code behind these three. They are suggestions and have not been applied.

| Project | What is repeated | Suggested refactor |
|---|---|---|
| Koel | `AddToFavorites` and `RemoveFromFavorites` share a 30-line `handle` method. Only the service call, action name and wording differ. | One shared base class or helper |
| BookStack | `PermissionsController` has four pairs of show and update methods, for pages, chapters, books and shelves. They differ in the lookup, view and message. | One private show and one private update that take the entity |
| Firefly III | A 45-line average calculation appears seven times across four report controllers. | One shared method that keeps the differences: sort order, and source or destination account |

### Vue templates

We compared what `scan` prices repeated code at with what real commits removed. Each is a refactor in Koel, solidtime or InvoiceShelf that replaced copies with a shared piece, picked because `scan` flags the code on the commit before, so it says nothing about how often a merge is missed. The estimate adds up the groups in the code the commit removed. Removed is lines deleted less lines added, tests apart.

| Project | Commit | What it shares | Estimate | Removed |
|---|---|---|---:|---:|
| solidtime | [`be50397`](https://github.com/solidtime-io/solidtime/commit/be503977) | The billable rate modals | 76 | 94 |
| InvoiceShelf | [`06a71fc`](https://github.com/InvoiceShelf/InvoiceShelf/commit/06a71fc7) | Password visibility icons | 80 | 111 |
| Koel | [`5550aa5`](https://github.com/koel/koel/commit/5550aa5cd) | A discard-changes guard and edit form parts | 91 | 223 |
| solidtime | [`0e9f652`](https://github.com/solidtime-io/solidtime/commit/0e9f652d) | Table sorting and its header cell | 227 | 92 |
| Koel | [`d0fa7fc`](https://github.com/koel/koel/commit/d0fa7fc57) | A sortable column header | 0 | 68 |

Over 12 commits the estimates came to 688 lines and 1,259 were removed. Three estimates were within 30%, and most were too low. Treat the number as a way to rank, not a promise. `spike/history.py estimates <binary>` prints all twelve.

How often a listed template group is worth merging is not yet reliably measured. See [bench/LABELS.md](bench/LABELS.md).

Copies also hide bugs. Pixelfed's `GroupMembers.vue` repeats its member list four times: three mark the founder with `member.role == 'founder'`, and the fourth still checks `member.is_admin`.

### Helping an AI agent

Measured with version 0.1.0, before groups were ranked by what a merge would save. We asked Claude Sonnet 5.5 for the 10 best refactors in BookStack, three times with Lyrebird and three times without. Averages:

| | Without | With Lyrebird |
|---|---:|---:|
| Cost | $0.73 | $0.17 |
| Time | 147s | 48s |
| Turns | 47 | 12 |

- **More consistent:** all three runs with Lyrebird found the repeated export, permission and notification email code. Without it, all three found the exports, two found the permissions and none found the emails.
- **Not a replacement for reading:** all three runs without Lyrebird found a repeated image listing action that no run with it reported.
- **Small test:** one project, one task, one model. It compares the suggestions, not finished refactors.

### Agent adding a feature

We gave Claude Sonnet 5.5 six feature requests in solidtime, each with something similar already in the code, 4 times with Lyrebird and 4 times without (48 runs). Lyrebird changed the outcome in 1 of 24 runs: told to run `check` on its new file, the agent saw an `exact` match to the Harvest importer and extended that instead of copying it. Agents already reused base classes and helpers without it in 16 of 16 runs on two of the tasks. Agents acted on `exact` matches only, never on `similar` ones. Handing the output back after the agent had finished changed the code in 2 of 9 cases. It added about 2 seconds and no cost per run. Small test: one project, one model.

### Finding edited copies

These figures are for PHP.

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

The same for blocks of Vue template with at least 12 tags and attributes, up to 300 per project. Koel was used for tuning, the other ten projects were not. `bench/run.py --recall <binary>` prints each one.

| Edit | Koel | Ten others |
|---|---:|---:|
| Text and values changed | 100% | 88-100% |
| Class lists changed | 100% | 88-100% |
| One attribute added | 98% | 87-100% |
| One attribute removed | 96% | 81-99% |
| One element added | 98% | 87-98% |
| One element removed | 90% | 74-94% |
| Wrapped in another element | 98% | 85-98% |
| Two neighbours swapped | 97% | 90-95% |
| Pasted into a bigger template | 100% | 95-100% |
| Several edits at once | 85% | 66-83% |

## What it won't find

- The same behaviour written in a genuinely different way. That includes a helper that already does what new code does by hand (a test agent wrote its own timezone check and never found the existing `TimezoneService::isValid`).
- Copies of very short functions that have also been heavily edited.
- It also can't tell you whether merging is a good idea. Two functions can look alike and have good reasons to stay apart.

- Small pieces of Vue template that have been edited. A few tags carry too little evidence.
- Vue styles, and templates written in Pug.
- A copy that is missing something the others have, such as a `:disabled`. It shows that copies differ, not which one is wrong.
- Copies between languages. PHP is only compared with PHP. TypeScript, JavaScript and Vue scripts are compared with each other.

By default it skips `vendor`, `node_modules`, test directories, `*.test.*`, `*.spec.*` and `*.min.*` scripts, JavaScript or TypeScript that looks minified (over 300 bytes a line on average), anything in `.gitignore`, and code someone else wrote or a tool generated: the folder a nested `composer.json` names as its `vendor-dir` (Nextcloud's `apps/*/composer`), JavaScript or TypeScript whose first lines have a `/*!`, `@preserve` or `@license` banner that names a release such as `1.9.4` (Leaflet, Chart.js), and translation tables such as `l10n/da.js`. To leave out more, list it in a `.ignore` file, which works like `.gitignore`.

## How it works

Nothing is sent anywhere and no AI is involved: each command reads your files and counts.

### Reading the code

`scan` and `check` start the same way.

```mermaid
flowchart LR
    A["Find source files<br/>skips ignored, vendored<br/>and minified files"] --> B["Parse each one<br/>with tree-sitter"]
    B --> C["Cut into functions<br/>and blocks of statements<br/>(templates: elements)"]
    C --> D["Keep two token lists:<br/>shape, names blanked<br/>and names kept"]
```

### `scan`

```mermaid
flowchart TD
    R["Read the code"] --> F["Put functions of the same shape together,<br/>then compare those sharing short runs of tokens<br/>(rare runs count for more)"]
    R --> S["Find repeated runs of statements<br/>and of template elements"]
    F --> P["Group them: exact, similar or related<br/>and estimate the lines a merge would save"]
    S --> P
    P --> D["Rank and drop repeats. Where functions differ in structure,<br/>count only the statements every copy shares"]
    D --> J["Join template and script groups<br/>from the same files, and rank again"]
    J --> U["Mark copies nothing refers to<br/>(the unused pass, run alongside)"]
    U --> O["Short text report, or --json"]
```

### `check <files>`

```mermaid
flowchart TD
    R["Read your files and everything under --root"] --> M["For each of your functions,<br/>find up to 3 closest matches"]
    R --> S["Find repeated statements<br/>that include your files"]
    M --> O["List them<br/>--fail exits 1"]
    S --> O
```

### `check --changed`

```mermaid
flowchart TD
    G["git diff against where BASE and your branch meet<br/>(default: the last commit)"] --> R["Read the code with your changed files<br/>as they were before the edit"]
    R --> T["Take each function you edited"]
    T --> S["Find similar functions you did not edit"]
    S --> H{"Do they still have a line you replaced,<br/>or lack one you added?"}
    H -->|yes| Y["Name the copy and the line"]
    H -->|no| W["Name one or two similar functions,<br/>or none if there are more"]
```

### `unused` (PHP)

```mermaid
flowchart TD
    D["List the classes, functions and methods<br/>your code declares"] --> V["Read the vendor/ packages they build on,<br/>to learn what a framework calls by name"]
    V --> C["Count each name in every text file Git lists,<br/>comments aside"]
    C --> W{"Written only where declared,<br/>and not called by convention?"}
    W -->|yes| L["List it, saying if it may be<br/>called from outside"]
    W -->|no| K["Leave it out"]
```

### `compare`

```mermaid
flowchart LR
    A["before.json"] --> V["Same version<br/>and level?"]
    B["after.json"] --> V
    V --> D["Groups, members and removable lines:<br/>before -> after"]
```

Vue templates are compared separately from scripts, so adding templates does not change which functions match.

### Languages

Each language is a block of settings in [src/language.rs](src/language.rs).

## Status

Early. Expect output and thresholds to change.

Working on Lyrebird itself? See [AGENTS.md](AGENTS.md).

## Licence

[MIT](LICENSE)

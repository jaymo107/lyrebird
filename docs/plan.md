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

## Unused code

`lyrebird unused` lists PHP methods and functions whose name is written nowhere else. The bar: at least 90% of the list not referred to, on projects the rules were not tuned on. "Safe to delete" is not the claim: a prototype of the same idea was right about that only 47% of the time, because of plugin and module APIs.

**Latest clean test, with framework hooks: 61 of 65 right (94%).** Eleven Laravel apps nobody had read (`clean5` in `spike/corpus.json`), the build frozen and the rules for judging written down first, up to 15 random items each, a call from a plugin in another repository counting as wrong. 147 items listed against 138 for the build before framework hooks, which scored 55 of 58 on the sampled items it also lists. The 4 wrong: an accessor spelled `getAvatarattribute` (PHP ignores the capital, the rule does not), two Backpack route methods built by name, and a menu method kept for NexoPOS modules. The first three have been fixed since, which removes only those three items on any project read so far. The figure is for the build before that, and the fixed build has had no held-back test of its own.

It took three rounds. Each failed set was then used to fix the rules, so only the next one counts, and three tries make a lucky pass likelier than one.

| Round | Right | What the wrong ones led to |
|---|---|---|
| `clean3`, 10 apps | 75 of 85 (88%) | trait hooks named after the trait, observer methods, names a framework builds (`handle*` in a Cashier webhook) |
| `clean4`, 10 apps | 53 of 64 (83%) | `laravel/ui`'s second source folder, property hooks in a trait, a parent hidden by the app's own class of that name. 6 of the 11 were calls from plugins in other repositories (Azuriom, biigle), which nothing in the repository shows |
| `clean5`, 11 apps | 61 of 65 (94%) | |

`clean4` also held a package, LaraBug, left out of its figure: all 4 of its items are public API.

**Before framework hooks, on Laravel apps, the main use: 69 of 74 right (93%).** The tool was frozen first, and the projects and scoring rules were written down before any item was read: Lychee, vito, speedtest-tracker, InvoiceShelf, pelican panel, Paymenter, krayin, bagisto, and laravel.io (which listed nothing), up to 15 random items each. freek.dev was picked too, but is now written in Rust, so it tested nothing.

| Project | Lychee | vito | speedtest | InvoiceShelf | pelican | Paymenter | krayin | bagisto |
|---|---|---|---|---|---|---|---|---|
| Right | 7/7 | 10/12 | 0/1 | 7/7 | 10/12 | 5/5 | 15/15 | 15/15 |

All 5 wrong were framework hooks the skips then did not reach: in a trait (Filament's `getFilters`, `getHeaderWidgets` and `getRelations`, a queue job's `retryUntil`), or on a model that extends Eloquent through the app's own base class (`getRouteKey`).

Right and wrong were judged by reading each declaration, checking the installed dependencies for hooks, and searching further when a name seemed likely to be built. That is less thorough than trying to disprove each one. Dependencies were installed after the tool had run, only to judge with.

**What the frameworks call** is read at run time from the installed `vendor/` folder (or the `vendor-dir` that `composer.json` names), not from a list in the tool, so a new framework or version needs no update. Every installed type gives its parents and the methods it declares. A method is left alone when an installed ancestor declares it (an override or an interface), when the ancestor's package asks for it by name (`method_exists($x, 'afterSave')`, `[$this, 'handle']`) or builds its name (`'get'.$key.'Attribute'`, `'handle'.$type`, `sprintf('scope%s')`) and the part left over is written in the app. A class is left alone when its package builds its name the same way (a `'Proxy'` or `'Extension'` ending), when something registers its ancestor (`is_subclass_of`, `registerForAutoconfiguration`), or when an ancestor in the app carries an attribute. Without `vendor/`, anything built on an outside parent is left alone, so a run without it lists less but not wrongly. A trait that cannot be read excuses only the methods that share a word with its name (`SendsPasswordResetEmails` and `sendResetLinkFailedResponse`): excusing every method of its users hid as much dead code as it cleared false marks. It costs 2 to 8 seconds on large apps. The prototype that proved the design is `spike/unused_design.py`.

Each signal was removed one at a time on the eleven tuned apps (118 right, 0 wrong with all of them): without the family rule 57 wrong, without names built from a string 50 (46 of them classes), without installed methods 7, without registered types 4, without the attribute rule 4. Two ideas that did nothing were dropped: class names written in a dependency's strings, and pooling a family by namespace.

**Held-back tests of the vendor-reading build.**

| Set | Right |
|-----|-------|
| Seven non-Laravel apps (Symfony demo, Fork CMS, Grav, EspoCRM, Shaarli, LimeSurvey, phpMyFAQ; the build was frozen first) | 42 of 64 (66%) |
| Nine Laravel apps, sampled items | 77 of 84 (92%) |
| Seven apps never used (Sylius, Koillection, Grocy, Craft CMS, Concrete CMS, SendPortal, Ampache; frozen first, 57 items) | 25 of 57 (44%) |

The last set is dominated by apps other people write plugins for. Craft, Concrete and Sylius's published components list public methods nothing in the repository calls, which may be their API, and those count as wrong; without those 22 items it is 23 of 35 (66%), the same as the first row. Where the build is wrong: getters read by Twig (`inventory.checkedItemsCount`; fixed afterwards, with no held-back result since), Symfony classes found by a name another package builds (`DependencyInjection/FooExtension`, found by `Bundle`; the rule needs the package to sit on the class's own parent chain, and here it is a different one), methods named by an attribute (`#[AsEventListener]` and `on*`), form collections that call `addX` and `removeX` by property name (a rule for it hid 5 right items for 1 wrong, so it was dropped), HTTP action methods routed from metadata (EspoCRM), methods found with `get_class_methods` (Ampache), and Yii's `get*` and `action*` magic. Laravel is the supported case; Symfony is not yet at 90%.

**How it got there.** The rules came from the prototype, tuned on BookStack, Koel and Snipe-IT.

| Sample | Right |
|---|---|
| Ported rules, five projects the prototype had seen (after the snake_case and `boot()` fixes) | 59 of 74 (80%) |
| Ported rules, four projects it had not | 29 of 45 (64%) |
| First clean test, eight new projects, Laravel, Symfony and others | 69 of 91 (76%) |
| Clean test on Laravel apps, before framework hooks | 69 of 74 (93%) |

What the mistakes led to:
- **Hooks in a dependency's class**, 14 of 22 wrong in the first clean test: every method but private ones is skipped in a class that directly extends something outside the app. Dependencies are never read, so there is no telling which of them are called. On that sample it took the figure from 76% to 98% together with the next two, and the eight projects went from 297 items to 225.
- **Livewire** reads `getTotalProperty` as `$this->total`, and calls `mount*` in a trait.
- **Names built from a string** (`'compile'.ucfirst($x)`, `"replace{$rule}"`, `'version_'.$number`): prefixes of four letters or more, in files that call by a built name, excuse what they start. Shorter ones were tried: `'get'.$field` hid 63 items on Nextcloud, of which 8 hand-read ones were really used.
- **Accessors called by a built name**: an accessor is excused when its class or a parent has the property. `$scheme_id` is behind `getSchemeId`.
- **Edited copies of dependencies** in an `overrides/` folder: skipped. It had held 169 of FreeScout's 186 items.
- **Small ones**: a bare `boot()` on a service provider, and a rule name after the first `|` in `'required|uniqueSlug'`.

What it misses, measured before framework hooks: of methods and functions a prototype's readers had confirmed unused, it lists 70 of 93. The rest are excused by a rule, or their name is also a column, a translation key or a word in a document. Skipping what builds on an unknown dependency also hides real unused methods, on models with a third-party trait and on Symfony repositories.

Symfony apps have not been tested since the rules changed, and libraries committed into the app (kanboard's `libs/`) are read as app code.

Files over 1 MB keep their comments, so their words all count. Parsing Invoice Ninja's committed build output for comments took it from 4s to 26s.

**Classes, traits, interfaces and enums** are listed the same way, and a dead one hides its methods. Left alone as well: commands and other classes found by their parent, policies, tests, attributes, and anything under a folder or namespace that a file searches (`glob`, Finder, `discoverResources`, `'App\\Adapters\\'.$kind`).

**Their first clean test failed: 27 of 83 right (33%)** on the nine Laravel apps above, every class item read. 38 wrong were Concord's model proxies, whose names it builds from the model's. 18 were vito's commands: the app has its own `Command` model, and parents are matched by short name. Both are fixed, and those apps now list 25, all right, which is no longer a clean figure. Tune and check: 40 of 41 sampled, after fixing two misses (`sprintf` namespaces and commands extending commands).

**Second clean test: 33 of 35 right (94%).** The build was frozen and the apps and rules written down first: eight Laravel apps never used here (`classes3` in `spike/corpus.json`), every class item read, dependencies installed afterwards to judge with.

| Project | UNIT3D | convoy | vanguard | yaffa | attendize | pinkary, LinkAce, OpnForm |
|---|---|---|---|---|---|---|
| Right | 4/4 | 16/16 | 7/7 | 1/3 | 5/5 | none listed |

Both wrong are yaffa's password controllers, which `Auth::routes()` from laravel/ui calls by name; skipped since. The sample is small and nearly half is one app, so read it as "about 90%", not a firm 94%. Symfony classes are untested.

The method skip for dependency subclasses still has the short-name problem.

**Vue components** are listed as `component Name` when nothing writes the file's name (PascalCase or kebab-case, `index.vue` by its folder) and nothing excuses it: a folder searched by `import.meta.glob`, `require.context` or a dynamic import path, or a name built from a string (`` `${kind}-fieldtype` ``). Learned from the repository, with no list of frameworks. Where fewer than three in four components (leaving out those a glob or a built name loads) are imported by file name, something else finds them, auto-imports or routes from folders, and no component is listed. `[slug].vue` is never listed, and a name stops at its first dot (`Editor.client.vue`). The scripts' globs and built names excuse only components, never a PHP class.

**First test: 70 of 70 right.** Every component listed on the 17 Vue projects of `bench/projects.tsv` (70, on 10 of them), judged by Claude Sonnet 5.5 against the whole checkout, globs and built names included, with Claude Opus 5.5 checking a random 14: no disagreement. These projects shaped the rules, so this is a tune figure, not a held-back one.

**Held out, ten public projects not in the benchmark:** the first build listed 28 components on OpnForm, a Nuxt app, at least 14 of them live (routes from folders, Nuxt Content components, `.client.vue` files). With the import share rule it lists none there (155 of 284 imported by file name) and keeps rconfig's 9 and crater's 2, which read as unused. The other seven list none. The 75% line sits between OpnForm (55%) and the lowest benchmark project that lists components; it was set after seeing OpnForm, so it needs a fresh held-back test. Three of the 70 sit in published packages (`@solidtime/ui`, Statamic) that other repositories may import. A first build let the scripts' globs hide PHP classes (20 items on four projects); PHP output is now the same as before.

**Fresh held-back test of the 75% line: 15 of 15 right.** Sixteen more public Vue projects, none used before, each with at least 42 `.vue` files, run on `main` at `65889b3` and every mark read against the whole checkout (tags in both cases, import paths, `import.meta.glob`, dynamic imports, routes, config). Five Nuxt (kanri, JiwuChat, agency-os, woonuxt, firefly-pico): all five stay quiet, with 2 of 35 to 73 of 228 imported by file name, so the line does what it was set to do. Six Vue apps: Geeker-Admin 1 listed, sun-panel 3, it-tools, helpdesk, admin-one-vue-tailwind and vue-naive-admin 0. Five Inertia apps: hr-management-system 6, larasonic-vue 1, sunday 4, escalated 0, hrms quiet. All 15 listed components are named nowhere (Jetstream and Breeze leftovers, a commented-out layout, backup copies such as `index copy.vue`); the only globs and dynamic imports in those repositories cover `Pages/`, `views/` or `apps/`, not the listed folders. One miss, not a wrong mark: hrms, a Pingcrm-style app, imports shared components without the `.vue` extension (`'@/Shared/Icon'`), so 38 of 51 (74.5%) count and it falls just under the line, which hides one unused component (`Shared/Questions.vue`). Counting an import path that ends in the component's name would fix it; not done, as no mark was wrong.

**TypeScript and JavaScript exports** are listed by name: `export function`, `class`, `type`, `interface`, `enum`, or an `export const` that is a function, written nowhere else in the repository. Not `export default`, `export { a }`, re-exports, `.d.ts` or `.vue` files, CommonJS, classes with a decorator, or constants that are not functions. Three filters came from the wrong marks on the first set of projects, and none is a list of frameworks:
- **Generated files** (the header or shadcn folder `apart.rs` already knows): 87 wrong marks in an openapi client.
- **Files no other script imports, re-exports, requires or `import()`s** (matched by the whole path, not the file name): a framework or runtime loads them. 5 wrong marks without it (a Next hook, a k6 hook, three stand-ins a Nuxt config aliases) against 27 right ones lost.
- **Published packages**: the nearest `package.json` has `exports`, `module`, `types` or `typings`, or has `main` and is not `private`. 219 wrong marks in packages whose `index.ts` re-exports with `export *`. `bin` alone is not a library.

A namespace import used as a whole (`Object.values(icons)`) excuses its file. So does the result of `require()` or `import()` that is passed on, indexed by a key or held in a name that is, and the excuse follows `export *` down to the files behind a barrel. Not seen: `import('./x').then(m => m[key])`. A name written only in a test file, a JSON file or a comment counts as written, as everywhere else in `unused`.

**Measured on the rules' own set: 103 of 103 right** (16 public projects, 10 of them apps that produce marks; the three filters were found on this set, so it proves nothing about new projects). **Fresh test, 12 projects never used (10 apps, 2 libraries; swr and got stay quiet):** the first build listed 83 marks and 71 were right (86%). The 12 wrong were a Nest class whose decorator registers it as an OpenAPI schema, and 11 ORM `relations()` constants in two apps (Drizzle reads them through the module as a whole, in Nuxt Hub through a virtual module), which no filter could see. The fix was general and not a framework list: a decorated class and a constant that is not a function are left alone. Re-read after the fix: 67 of 67 right, 4 right ones lost. That set was used for the fix, so it does not count; **3 more apps never used (a Next dashboard, Chatwoot's JavaScript, Mastodon's) after the fix: 54 of 54 right.** On the benchmark's PHP and Vue projects, 57 TypeScript and JavaScript marks appear and 54 are right; the 3 wrong are the runtime helper Laravel Wayfinder writes beside its generated routes: no header, and nothing in the repository says it is generated.

**Parameters every call fills the same way** are listed after the items. A parameter with a default that no call overrides (`never passed`), or one that three or more calls all pass as the same fixed value (`always 'GBP'`); a function is checked only when its name is declared once and every written mention of it is a call that was read or an import, so tests (read as text only), templates, callbacks by name and strings leave it alone. Measured on public projects the rules were not tuned on, each hit read by an AI judge against "the change is shorter and no harder to read, and follows the project's conventions": 29 of 30 on 8 projects (freescout and the other seven; freescout is a library and stays quiet), 25 of 30 on 5 more, 11 of 12 on 5 more. Never passed: 20 of 21 on the first set, 17 of 21 on the second (the four wrong are a vendored copy of a library with no banner), 7 of 8 on the third. Always the same value: 9 of 9 for three or more calls, but 6 of 16 for exactly two (two callers happening to pass the same literal), so two is not enough; a parameter name shared by four or more reported functions (`ncMeta` in 32 methods of one project, `now` clocks) is a project convention, not dead flexibility, and is left out. Both of those limits were set after reading the first two sets, so only the third set is clean. Volume is at most 0.04 lines per 1,000 lines of code (23 hits in 4.5 million lines at most). The known misses: a vendored library copy without a banner (`public/js/vue.global.js`, 5 of the second set's wrong ones), a method that is an extension point for modules the repository does not contain (Bagisto `addTemplate`), and a function a `tests/` file also calls, which is why `elementCenterPoint` in excalidraw is not found (explorer's three named examples: 2 of 3; 21 hits on snipe-it, BookStack and excalidraw against the explorer's 33).

## Copied-in code

Many identical "copies" are code nobody here wrote. Measured on eight public projects (BookStack, Koel, Snipe-IT, Firefly III, Monica, Pixelfed, Laravel framework `src`, Nextcloud `apps`), reading every group in the default report. Junk was 15 of Firefly III's 21 groups (Leaflet), 1 of 1 on Nextcloud (Composer's `ClassLoader` ×34, which filled the whole budget), 1 on Pixelfed, 1 on Koel (a committed build) and none on Monica, Snipe-IT and the framework. BookStack's 5 Lexical groups are an edited fork and are left in. In `--all` there were 152 junk groups on Nextcloud (146 of them `l10n/*.js` translations), 69 on Firefly III, 39 on Pixelfed.

Signals tried, scored by dropping the flagged files from the saved groups, and by hand over every flagged folder:

| Signal | Junk groups removed (default, `--all`) | Real groups hidden |
|---|---|---|
| Nested `composer.json` `vendor-dir` | 1, 5 | 0 |
| Release banner (`/*!`, `@preserve`, `@license` and `1.2.3`), JS and TS | 16, 69 | 0 |
| Locale file in `l10n`, `i18n`, `locales`, `lang`, `translations` | 0, 146 | 0 |
| `.gitattributes` `linguist-vendored` | 1, 15 | 35 (Monica and Pixelfed mark their own `*.js`) |
| Licence file beside a manifest | 1, 4 | 632 (every `Illuminate/*` has both) |
| `@license` or `@copyright` tag | 1, 39 | 46 (Nextcloud's own headers) |
| Banner without a version | 16, 67 | 31 (Nextcloud writes `/*!` for its own SPDX header) |
| Folders `public`, `dist`, `build` | 15, 69 | 49 (Firefly III's own `public/v1/js`) |
| "Generated" header | 0, 3 | 0 |
| Linter ignore files | not usable: Firefly III's `.prettierignore` lists its own code |  |

Since added: a line over 20,000 bytes (JS and TS). Nine dart2js builds in Invoice Ninja average 35 to 56 bytes a line, so the average passed them, and `scan` ran out of memory. It skips no file of the benchmark; in the `spike/corpus.json` projects it newly skips 20 files in 7 of them, all built, vendored or generated. PHP is left out: it has hand-written data lines of 89,000.

The first three are built. Left alone: Lexical in BookStack, and the twitter-text port in Pixelfed (`app/Util/Lexer`, 16 of Pixelfed's 66 `unused` items), which only the `@license` tag finds. Not measured: "same file under `vendor/` or `node_modules/`", because none of the projects has them installed.

After the change the default report drops from 21 to 10 groups on Firefly III, and Nextcloud's changes from one group to twelve, all in `apps/*/lib`. Group lists and order are otherwise the same on the tuned and held-back projects. Loose groups that shared code with the removed copies may gain or lose a member as rarity shifts (one Firefly III group went from 20 to 23 members), and `removable` changes by one line in about 50 groups.

## Agent-in-the-loop test

`spike/agent_reuse.py`, six feature requests in solidtime (`spike/agent_reuse_tasks.json`), Sonnet 5.5, 4 repeats, arms: no tool, told about `check`, and no tool plus the `check` output handed back once afterwards. Hand-read verdicts in `spike/agent_reuse_verdicts.tsv`.

- Little effect. Tool arm: 1 of 24 runs changed (an `exact` match to the Harvest importer, so it extended that). Hand-back arm: code changed in 2 of 9 follow-ups. Four of six tasks left no room: agents already extend base classes and call helpers without help (16 of 16).
- Only `exact` made agents act: 1 of 7 runs. `similar` 0 of 3, repeated statements 0 of 10. They ran `check` once, after writing the file, never before.
- No paging problem: output was short (median 245 characters).
- It cannot find a helper that does the job in different code: 7 of 8 runs wrote their own timezone check instead of calling `TimezoneService::isValid`.
- Cost: about 2 seconds and 1 turn per run, no extra dollars. A hand-back follow-up costs $0.08 and is sent only when `check` has output.
- The automatic count (added lines inside flagged functions) agreed with hand reading on 14 of 20 runs. It counts convention skeletons (a rule class shaped like another, a mail's `build`) as copies and misses reimplemented helpers.
- Small: one project, one model, tasks written by us who knew the near-match.
- Caveat: every run also loaded the author's global agent instructions, which say to extend existing code before writing new. `--setting-sources project` does not stop that, probably because the clones sit under the home folder and instruction files are read from parent folders. So "agents reuse without help" holds for agents given that instruction, not for agents in general. Fixed: runs now default to `/tmp/lyrebird-agent-runs` and refuse a folder under home. Tested in the ticket 16 pilot: with clones under `/tmp`, no instruction files were loaded, and Sonnet 5.5 still called the existing helper in 4 of 4 tasks without the tool.
- Cleanup test, `spike/agent_cleanup.py`: does an agent told "make this codebase simpler without changing behaviour" remove more code safely with `scan` output than without? Koel `app/` (pinned in `bench/projects.tsv`), Sonnet 5.5, USD 1.50 and 45 minutes per run (up to 4 messages), arms N (no tool) and T (`lyrebird scan app` in the prompt, `lyrebird` allowed). The patch goes to `bench/yield.py` (change kind `patch`): lines removed count only with no new test or PHPStan failure. A blind Opus 5.5 call accepts or rejects each change under the `bench/LABELS.md` rule. Bar: T at least twice N's safe lines, no more tokens, and no overlap across 3 repeats per app.
  Pilot, 1 repeat each, no instruction files loaded: N removed 6 lines (an unused helper and a stray docblock; the reviewer rejected the helper as public API), T removed 33 (three identical preference classes onto a shared parent, accepted). Nothing broke. Both sessions stopped on their own after under a minute and about $0.17, far below the budget, and 4 Bash calls in each were denied, in N its scripted dead-code searches. One repeat proves only that the harness works.
  So each run now gets up to 3 "keep going" messages, stopping when one changes nothing, within one budget for the whole run (same rule and money in both arms), read-only `grep`, `find`, `wc` and `sed -n` are allowed, and the reviewer may read and search the unchanged code (it had rejected deletions on a guess that something might call them).
  Pilot 2, $0.85 a run, 1 repeat: N removed 146 lines in 3 messages ($1.08, 45 turns, the budget ended it): 9 unused classes, middleware left over from an older Laravel layout and a helper; nothing broke, and the reviewer with the code accepted all 9. T removed 39 in 2 messages ($0.30): the same preference-class merge as before, then said nothing else was worth changing, leaving the other `scan` groups alone as not shorter or needing flags. On this app the agent's own search for dead code beat the tool's duplicate list, which does not show dead code. One repeat; not a result.
  Pilot 3, $0.60 a run, 1 repeat: arm T now gets `lyrebird unused app` output after `scan`, as a user would; nothing else changed. N removed 1 line (2 messages, $0.44, stopped by choice), T removed 148 (2 messages, $0.53): eight deletions of code nothing refers to (exceptions, a middleware, an interface, value objects, a helper, a method) plus a 51-line preference-class merge; nothing broke. The reviewer accepted the 8 deletions (105 lines) and rejected the merge, which moved each preference's own default into the parent. N's 1 line is far from pilot 2's 146, so the agent varies a lot between runs: one repeat each does not separate the arms.
  Fair-test fixes before the full run (the pilot 3 comparison had confounds): both arms now get the same USD 1.50 run budget and single read-only search commands (`grep`, `find` without `-exec`, `wc`, `sed -n`); shell loops are denied in both arms because Claude Code's permission check refuses a command with a variable it cannot see before it runs, and so are `php -r`, scripts and project code; every denied command is recorded per arm and listed by `report`; the clone and review folders are random letters (the old folder name said `lyrebird`, and the arm), the clone has no remote or reflog naming its source, the binary is in a random-letter folder, and the agent's `PWD` is the clone with no `OLDPWD` or `LYREBIRD_*` variables; the headline is the lines the reviewer accepted with nothing broken (pilot 3's T: 105, not the 148 net removed), with net lines shown beside it. `lyrebird` is on PATH in both arms, but only T's allowlist has `lyrebird *`, so an N attempt is a recorded denial. Result files from before this change have no `accepted_safe` and are not comparable.
- A rerun with PHP, TypeScript and Vue tasks (`spike/agent_reuse_tasks_rerun.json`, run with `LYREBIRD_AGENT_TASKS`) stopped after a one-repeat pilot, same instructions loaded. The hand-back changed nothing in 2 of 2 follow-ups. In both tasks where the tool arm did better than no tool, the agent had written that code before `check` reported anything. Too small to conclude from.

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

    lyrebird scan [path] [--only app/Actions] [--budget 8000] [--all] [--from 22] [--json] [--no-unused]   what is duplicated here?
    lyrebird dismiss <id>... [--root .]                                          leave this group alone
    lyrebird check <file>... [--root .] [--fail]                                 is there already something like this?
    lyrebird check --changed[=BASE] [--root .] [--fail]                          which copies did I not change?
    lyrebird compare before.json after.json                                      did it go down? (totals only)
    lyrebird unused [path] [--budget 8000] [--all] [--json]                      what does nothing refer to?

- `check` is the one agents run while writing code. `--fail` exits 1 when there is a match, for CI and hooks.
- `check --changed` compares with the old contents of changed files, so a copy is still recognised after a big edit. A match is strong when it has every line the edit removed (names and values kept, variables blanked), or for a pure insertion the same two neighbouring lines. Comment, layout and variable-name edits are ignored. `--fail` only counts strong matches.
- `scan` ranks by lines a merge would save. Passages: repeated lines, minus 4 for the new function and 1 per call, or 5 per call when the passage can return early, because every caller must then check and return. Functions: repeated lines, or, where the structure differs, only what the copies share without a branch (below). The costs are estimates, checked by reading groups in Monica and Firefly III. About a quarter to a third of groups save nothing; text output only counts them. `related` groups are not hidden for saving nothing. Leaving a passage with `continue` or `break` is not counted as an early return, so those few savings read high.
- Functions that differ in structure are priced by the runs of top-level statements that every copy has, in order and with nothing between them, lined up by shape with the literal items of lists ignored (`Statement.loose`). An extra literal item is passed in as part of the list, so it is one more value passed and its own lines are not counted; an extra argument, variable item or statement is still a difference in structure. Each run is priced like a passage and counts only if it saves a line, the copies differ in at most 3 values inside it, and no copy has it give a value to more than 1 variable that the rest of the function reads. The group's saving is their sum, the header names them (`same lines 7-14, 15-26 of the first copy`), and with none it saves nothing. Markup is priced as before. A group is priced this way only as repeats are dropped, after ranking by the line count: one priced at nothing is then still found under `--all`, and hides no group that saves lines. Ranking by the new price first removed such functions from the report altogether, and planted TypeScript recall fell by up to 6 copies in 300. The variables are found from syntax (`Language::assigns`), so it misses one changed by a call (`preg_match`'s matches, `array_push`), read by a name built at run time, or set by a PHP `foreach`; a name that only appears in a later string or comment counts as read, and a different value inside a loop or `if` breaks the run at that whole statement. Statement groups have no such limits.
- Identical PHP methods are priced as a trait instead: the repeated lines, minus 8 for the trait file, 1 per class for its `use`, and 1 per class in another namespace for the import. Methods held by the same classes share one trait. This replaces the groups made of the same code, and when a trait would save under five lines (the same floor as templates) they save nothing. See "Trait moves" below.
- The `~N removable lines` total counts each source line once. Groups are walked in rank order and each earns its saving times the share of its lines no earlier group has claimed, because a function group and the passages inside it, or a component and its parts, would otherwise count the same lines twice. Per-group numbers do not change. On six public apps the total fell 3-12%: BookStack 2,949 to 2,846, Koel 1,960 to 1,891, Snipe-IT 28,311 to 25,339, Firefly III 21,484 to 19,140, Monica 14,432 to 12,669, Pixelfed 15,425 to 13,925 (`scan`, default level). A passage group with copies both inside and outside a duplicated function earns a little less than a merge would save, so the total errs low.
- `compare` refuses reports from different versions, because what counts as removable can change.
- `scan` stops at the budget (characters), then says how many groups were left out.

Matching rules:

1. **Functions.** Runs of 8 shape tokens and 5 name tokens, each weighted log2(1 + functions / functions containing it). Match when shared weight >= 15 x log2(1 + functions) and either view's overlap >= 0.5.
2. **Contained** (`check` only). Shared weight / smaller function's weight >= 0.7.
   **Strictness.** `--level exact|similar|related`, default `similar`. Each level includes the ones before it. `exact`: same shape, only names or values differ (statement runs qualify). `similar`: the limits above. `related`: 0.3 and 0.5, labelled as weaker, ordered by shared evidence, listed last. The output always says how many more groups the next level would add, so nothing is hidden silently. `--fail` uses the chosen level.
3. **Single-statement bodies** match on the names view only. Copies with the same names and values and 20+ tokens are exact without the rarity floor, which grows with the project and dropped them, or left them as statement runs. Values include keywords such as `true` and `int`.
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
    minified_line: Option<usize>,         // skip files whose average line is longer, or any line over 20,000 bytes: build output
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

    src/main.rs  language.rs  language/php.rs  language/php/unused.rs  language/vue.rs  language/exports.rs  unit.rs  matching.rs  component.rs  traits.rs  changed.rs  unused.rs  report.rs    tests/fixtures/php/

Crates: tree-sitter, tree-sitter-php, tree-sitter-typescript, tree-sitter-html, clap, serde, serde_json, ignore (respects .gitignore). No infrastructure, no AI calls.

**Connector boundary.** Everything language-specific lives in `language.rs`; matching, grouping and reports never know which language they are reading. Connectors that share an `id` are compared with each other, and no others.

TypeScript, JavaScript and Vue scripts share one token space, so a copy moved between them is found. What the second language settled:
- Variables and called functions share one node kind (`identifier`), so `called` looks at the parent. Python will need the same.
- The PHP thresholds carry over. Planted copies of up to 300 TypeScript functions per project, from `.ts` files and `<script lang="ts">` blocks, cut out and edited as text rather than with a parser, so not directly comparable with the PHP table. Koel and solidtime are the tuning set from here on; `bench/run.py --recall <binary>` prints each project.

| Edit | Koel | solidtime | Held back (7) |
|---|---|---|---|
| variables and literals renamed | 93% | 94% | 87-98% |
| method names changed | 95% | 95% | 94-98% |
| property names changed | 94% | 91% | 89-98% |
| type names changed | 96% | 97% | 96-100% |
| one line added | 87% | 85% | 75-95% |
| three lines added | 81% | 80% | 68-91% |
| one statement removed | 67% | 67% | 56-74% |
| two statements swapped | 79% | 81% | 79-90% |
| pasted into a bigger function | 97% | 98% | 93-100% |
| drift light | 87% | 85% | 67-95% |
| drift medium | 66% | 66% | 59-76% |
| drift heavy | 45% | 52% | 41-62% |

Functions nested inside each other never match. Before that rule, a composable matched its own callbacks.

JSX inside a Vue script (`lang="tsx"`) is not understood: those functions are missed, and only the passages around them are compared.

**Vue templates.** Parsed with tree-sitter-html after hiding what it would misread: component names that HTML treats as void or closes early (`<Link>`, `<Option>`), and `<` and `&` inside text and `{{ }}`. Every replacement has the same length, so positions hold. Design choices that came from measurement:
- Templates have their own matcher and rarity weights. Sharing them would change which functions match.
- Tag and attribute names stay in the shape; values and text are the names. Closing tags count, otherwise blocks nested differently look identical.
- An `<svg>` is one token. Icons otherwise match each other.
- Cost of a merge: the new file, props (page state it reads, plus what differs between copies), an import and a tag per use. Common tags line up by chance, so only stretches of eight or more neighbours count as shared. The saving is multiplied by the similarity, and under five lines counts as none, because such groups were not worth merging when read by hand.

Planted copies of blocks with 12 or more tags and attributes, up to 300 per project. Templates were tuned on Koel; the other ten projects were held back. `bench/run.py --recall <binary>`:

| Edit | Target | Koel | Held back (10) |
|---|---|---|---|
| text and values changed | 95% | 100% | 88-100% |
| class lists changed | 95% | 100% | 88-100% |
| one attribute added | 90% | 98% | 87-100% |
| one attribute removed | 90% | 96% | 81-99% |
| one element added | 90% | 98% | 87-98% |
| one element removed | 75% | 90% | 74-94% |
| wrapped in an element | 85% | 98% | 85-98% |
| two siblings swapped | 85% | 97% | 90-95% |
| pasted into a bigger template | 80% | 100% | 95-100% |
| several at once | 75% | 85% | 66-83% |

Monica 5.x is the low end of most rows. With no minimum block size (`SMALLEST=0 spike/plant_vue.py`), recall is 35-96% over 13 projects.

The precision of template groups is not yet reliably measured (`bench/LABELS.md`). The target is 60% worth merging. The formula above was chosen from an earlier round of hand reading.

Estimates against 12 real refactor commits in Koel, solidtime and InvoiceShelf, each picked because `scan` flags the code beforehand (`spike/history.py estimates <binary>`): 688 lines estimated, 1,259 removed, 3 within 30%. Most miss low, and three were priced at 2 lines or fewer.

`check --changed` on real history (`spike/history.py replay <binary>`, commits from July 2023 to the pin). A repeated edit is a template hunk made again, line for line, by a later commit in another file that already had the old lines. Ordinary commits are the last 200 that edited a template (110 in Pixelfed, 42 in Monica 5.x). "Scripts only" leaves out what was found through templates.

| Project | Repeated edits named, scripts only | With templates | Ordinary commits with output, scripts only | With templates | Usual length |
|---|---|---|---|---|---|
| Koel | 1 of 12 | 1 of 12 | 15% | 26% | 4 lines |
| solidtime | 0 of 33 | 9 of 33 | 20% | 35% | 6 lines |
| Pixelfed | none | none | 25% | 48% | 6 lines |
| Monica 5.x | 0 of 2 | 0 of 2 | 21% | 62% | 8 lines |

Tried and left out: **flagging the copy that lacks something the others have** (an attribute, a condition). The flagged differences were nearly all deliberate.

Templates add to scan time. Over the `.vue`, `.ts` and `.js` files of 16 projects, `scan --no-unused` took 1.1 to 6.9 times as long as with each `<template>` block blanked. The target was twice; 11 miss it, though no scan took more than 0.9s.

Known TypeScript noise: runs of unrelated constants (`const A = 1; const B = 2;`) share a shape and can rank mid-list. Committed generated files with no header or config to say so rank high too; the route helpers in uptime-kita, which filled its whole top 10, now have a header rule (see "Kept apart"), but its folder index files have no header and keep three such groups listed.

**Small statement runs kept apart.** A statements group saving under 3 lines per copy (`removable < 3 * copies`) is marked `declarations` unless every copy says the same, which keeps it listed but ranked after the other exact groups (ranked last only after repeats are dropped; ranked earlier it lost its lines to groups saving less and planted recall fell by up to 164 of 2068). On the 22 bench projects the top 10 went from 123 act / 80 not / 7 unread to 123 / 72 / 14, so labelled precision 60.6% to 63.1%, planted recall, frozen merges and `(unused)` marks unchanged. The 3 was chosen looking at all bench labels. On 6 public projects not in the bench (akaunting, bagisto, element-plus, flarum, nuxt/ui, vueuse) the top 10 hardly moved (one swap) and the listed groups fell 12 to 17%; of 26 hidden groups read by hand 23 were right to hide.

Frameworks: rarity weighting already plays down each repo's own boilerplate. Add framework tuning only where measurements show noise it does not handle.

**Delete, don't merge in `scan`.** `scan` calls `unused` once, when a listed group has a PHP member, and marks each member inside an unused item (a method, or a method of an unused class) with `(unused)`, plus one line per affected group. Items `unused` flags as possibly called from outside, and libraries, are not marked. Ranking and prices do not change, so a group whose copies are all unused is still priced as a merge, not as deleting every copy. On the 22 projects of `tune`, `check` and `clean5` the old and new output differed only by those lines. It reads the repository a second time, on its own thread while the matching runs, and not at all in a library or outside Git. Of `vendor/` every file is read, but only the packages the app's classes build on are parsed, directly or through a parent, plus any file that says it looks for subclasses; parsing all of it was most of the cost (Invoice Ninja: 86,753 files and over 4 GB of memory). The same tree gives a PHP file's declarations and its comment-free text, so it is parsed once. Wall time on a 10-core, 24 GB Mac, best of 3: without `vendor/`, 1.1 to 1.9 times `--no-unused` (worst: Invoice Ninja `app/`, 1.8s to 3.4s); with it, 1.4 to about 3 times where the app has code of its own (Invoice Ninja `app/` went from 19.2s to 5.0s, solidtime 6.9s to 1.4s, Pixelfed 8.7s to 2.9s). `--no-unused` skips the pass. Eight marked members hand-read on Pixelfed and Invoice Ninja were all unreferenced.

**Copies left out of groups.** Two ways a copy went missing. (1) `drop_repeated` dropped a group when most of its lines were already listed by one earlier group, even if one copy was listed nowhere: two files sharing a long run hid the group that held a third copy. A group now survives when it has a copy of at least 20 lines that fewer than half listed lines cover (`NEW_COPY_LINES`; at 10 it brought back hundreds of tiny repeats). A group kept this way claims no lines, so it never hides a group after it: the first version did, and lost 6 exact groups on Snipe-IT and 6 on Firefly III. On the benchmark nothing is lost at any level, and groups are added: 0 to 7 per project at `similar`, up to 65 at `related`, 6 and 4 at `exact` (Snipe-IT, Firefly III). Every `similar` addition was read (14 of 15 worth acting on). (2) Not done: a function similar to one member of a group but not to the others (Pixelfed `moderatePost`: 0.65 to one copy, 0.41 to another) has no group, because a function must be similar to every member to join one. Attaching it to the group it matches best fixed that case and raised planted recall by 36 copies, but it re-cut 50 to 64 groups per project at `similar` (64 lost, 47 added on Snipe-IT) and 40% of a hand-read 20 were not worth acting on. Next try: list the stray function as a pair with its best match without touching the existing group, or require a higher similarity than 0.5.

**How good is the top of the list.** `bench/run.py` also scores the top 10 `scan` groups of each project, on a full checkout, against frozen labels (AI judgements, `bench/LABELS.md`). On the first eight projects, at main `8b2bd69`: 46 of 80 worth acting on. Laravel framework 10, Snipe-IT, Firefly III and Monica 8, Pixelfed 5, BookStack and Koel 3, Nextcloud 1. Of the 34 others, 9 are route tables and 8 are database migrations. On all 22 projects, with the Vue and TypeScript ones: 99 of 219 (45%). Most of those labels were made under an earlier version of the judging rule, so read the figure as rough. Of 50 members marked `(unused)` there, 47 are named nowhere.

**Kept apart.** Groups whose copies are all migrations, all generated (a UI generator's folder, or a header comment), or runs of literal-argument calls that share only their shape are no longer listed by default. On the top 10 of all 22 projects this moved 46% to 58% (quick tier, where the rules were chosen: 29% to 45%; full-tier-only projects: 53% to 63%), and 9 projects now reach 7 of 10 where 6 did. One group labelled act is hidden: a computed repeated across shadcn components in sharp, labelled under the old judging rule. Keeping identical call runs listed cost one group on the quick tier. No path rule for committed Wayfinder output: the official starter kits keep it in `.gitignore`.

**A header that only cites a line.** A comment in the first 15 lines that is nothing but a pointer to a line of another file (`@see app/Users.php:19`) also marks a file as generated: generators write these, people do not, since they go stale. It names no tool. Of the 22 benchmark projects only uptime-kita has such files (163, its committed route helpers); in about 90 other public projects there are none. Top-10 precision on the benchmark moved from 57% to 59% (123 of 210 act, 80 not, 7 unread: 1 act and 6 not on reading): all ten old top groups of uptime-kita left, and no other project changed. Three of the new entrants are still its generated route helpers, listed because one folder index file (`index.ts` that only imports others) has no citation and one unmarked copy keeps a group listed.

**Known misses.** `bench/merges.json` holds refactors from public histories that made the code shorter and that `scan` does not point to on the commit before. Each is one pattern to teach: hand-written code a framework trait provides, subclasses that only restate configuration, sibling commands folded into one, the same pass-through method in many classes, one-method controllers folded into one, documentation classes that mirror other types, a subclass that copies its parent, one wrapper around different content, repeated branches in one Blade view, and repeated component styles.

**Evidence floor 20 to 15.** Small copies (under about 50 tokens) were the largest single cause of planted copies lost: 79% of 7,355 losses were under the floor, and about half of those shared at least half of it with good overlap. At 15, planted copies found rose in every edit of the benchmark except `pasted_into_bigger_function` (1 fewer in PHP and in TypeScript): +1,733 found against 38 pairs lost, which are pairs that now sit in a larger group of three or more copies (18 with both copies still listed elsewhere, 16 with one, 4 with neither: two Vue `<Field>` pairs on solidtime, still found at `related`). Tried at 12 and 10 for recall only: another 1 to 3 points each, with more small framework declarations, so not taken. On four projects not used for tuning, planted recall went Flarum 83.9% to 86.9% (PHP), Lunar 85.2% to 88.1% (PHP), tRPC 85.9% to 87.8% and VueUse 86.9% to 88.8% (TypeScript), VueUse Vue 95.0% to 95.9%. Koel's hand-written `booted()` UUID methods are found. About 9% more groups are listed, mostly low in the list. Top 10 against the labels is level (60.6% to 61.1% once the 13 new entrants were read: 8 act, 5 not) and the top 5 templates go from 73% to 77% (7 of 8 entrants act). Read at random on six projects not in the benchmark, 7 of 30 newly listed groups were worth acting on, against 3 of 15 groups that were already listed: the added ones are the same long tail, mostly 4 to 9 line framework declarations and demo or test code. CPU time rose 3 to 8%.

Known limits: same behaviour written differently is not found (needs embeddings, left out). Very short functions carry too little evidence.

## Finished when

Matching can always be improved, so this is the bar for 1.0:

1. At least 7 of the top 10 `scan` groups per project are worth acting on.
2. At least 9 in 10 `unused` items really are unused.
3. It finishes on every benchmark project.
4. An agent acting on the top groups leaves less code, and the project's tests still pass.

After that, fix what real use turns up. Exact rules in the tool's own arithmetic are checked with [Kani](https://github.com/model-checking/kani) (planned).

## Next

1. ~~Paging: `scan --from 22` continues where the last page stopped.~~ Done.
2. ~~Agent-in-the-loop test~~ Done, see below. The `statements xN` listing in `check <file>` now stops at 3 members plus "+N more" (agents ignored it all 10 times it appeared). Open from it: try one line saying what `exact` means, judged by a rerun of that test.
3. Python connector. Check: no changes outside `language.rs` and tests.
4. ~~A planter for TypeScript~~ Done: `spike/plant_ts.py`. It cuts functions out by indentation, so its figures still do not compare directly with PHP's.
5. ~~A repeatable benchmark over pinned public projects~~ Done: `bench/run.py`, see above.

Unused code (`lyrebird unused`), one kind at a time, each measured on hand-read results before the next starts. PHP methods, functions and classes are done, and Laravel is the supported case (about 92% on apps nobody had read).
1. ~~Vue components.~~ First slice done (above). Next: a held-back test on Vue apps never used here, and file-based routing.
2. TypeScript and JavaScript exports, after comparing with knip. Read `node_modules` the way `vendor/` is read.
3. Symfony, Yii and other non-Laravel PHP, deferred because nobody here uses them. Non-Laravel apps scored 66%, short of the 90% bar. Do the fresh held-back test of the current build first, on 6 to 8 apps never used (the Twig fix has none), then in this order, each with tests and measured on the tuned and held-back sets:
   - A built name applied across packages: `Bundle` builds `FooExtension` for a class whose parent chain meets another package, so the gate must follow a package's own dependencies, not only the packages on the chain.
   - Reflection dispatch: `get_class_methods(X::class)` plus a call by name means every method of `X` is called.
   - Attributes the framework looks up (`#[AsEventListener]` and its `on*` methods), learned from `vendor/` and not from a list.
   - Platforms with a plugin API (Craft, Concrete, Sylius components): mark public items as possible API instead of listing them as dead. Changes what the output says, so decide that first.

Later, all without AI:
- **Roll-ups.** Classes or folders that share several groups, shown as one line (`Actions/Orders <-> Actions/Refunds: 6 groups`), so related findings read as one refactor. Built from the groups, not a separate folder-level match, which would miss duplicates across folders.
- ~~**Dismissals.**~~ Done: `lyrebird dismiss <id>`. The id is a hash of the copies' tokens, operators included and comments and layout not; spaces inside strings and text count. Not yet for `unused` items or `check` matches.

Left out for now: AI filtering of results, embeddings, caching, CI templates, visual map.

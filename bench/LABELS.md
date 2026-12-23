# Hand labels

`labels.json` says, for the groups at the top of `scan`, whether an agent asked to make the codebase simpler should act on them. **The labels are AI judgements, not a person's.** Spot-check them before quoting a figure as fact.

A second model, shown the rule but not the labels, checks a random sample of each judging pass, and where the two differ its answer is taken.

| Pass | First judge | Second judge | Sample | Disagreed |
|---|---|---|---|---|
| First 80 groups | | | 32 (4 random per project) | 3, all close calls |
| 185 items added with the Vue and TypeScript projects | Claude Sonnet 5.5 | Claude Opus 5.5 | 63 (up to 4 random per project) | 11, 5 of them close calls |
| 44 groups that entered a top 10 when function groups were first priced by shared runs, under the rule below | Claude Sonnet 5.5 | Claude Opus 5.5 | 10 at random | 0 |
| 29 groups that entered a top 10 when some code was kept apart | Claude Sonnet 5.5 | Claude Opus 5.5 | 8 at random | 1 |
| 5 groups and 3 `(unused)` marks that entered when identical short functions were found | Claude Sonnet 5.5 | Claude Opus 5.5 | the 5 groups | 0; one mark corrected by checking the code |
| 1 group and 27 `(unused)` marks inside Vue components that entered when unused components were listed | Claude Sonnet 5.5 | Claude Opus 5.5 | the group and the 1 mark the first judge doubted | 0 |
| 9 `(unused)` marks on TypeScript exports (8 in solidtime's e2e helpers, 1 in uptime-kita) that entered when exports were listed | Claude Sonnet 5.5, each checked with `git grep -w` | none yet | none | n/a |

A person then ruled on those 11. A blind second opinion from Claude Opus 5.5, given their principles and not their answers, agreed on 8 of the 10 they had decided, and its answer was taken on those they differed on or left open. The final answers match the first judge on 6 of 11 and the second on 5, so the rule below was rewritten. The first judge's `act` was wrong on 5 of 10; **labels made under the old rule, which is all the others but the last row's, are not yet reliable.**

## The rule

Judge the group as listed, after reading every copy (at least three when there are more).

**act**: a maintainer would accept a change that removes the duplication. All of these hold:

1. The copies do the same job, not only have the same shape.
2. One shared piece (function, trait, parent method, component, data-driven loop) can take over the copies, or the large part they share, or a copy can simply be deleted.
3. The code gets shorter after paying for the shared piece and the calls to it. A small saving counts when the change is easy to undo and follows how the code around it is written.
4. It needs no new flag or branch. Only the parts that are the same move into the shared piece; the differences stay with the caller as content, values or functions. The identical part must be worth extracting by itself.
5. It follows the project's own habits. Where a framework lets code be written or left out, do what the project mostly does.
6. The result is at least as easy to read, with no more than about three differences to pass in.

**not**: anything else. In particular:

- The same shape with a different meaning.
- Code the framework wants written out: relationship declarations, validation rule arrays, resource field lists, route or option tables.
- Generated code, including components a UI library's tool wrote into the project, even if edited since. A merge is only possible if hand-written copies can use the generated one unchanged.
- Code that must stay apart: database migrations, translations, vendored files, copies kept for compatibility. Code taken from elsewhere that the project now edits as its own counts as its own. Separately shipped packages of one repository count as apart only when there is no common dependency the shared piece could live in.

When only part of a group passes (say two of five copies), label **act** if that part alone passes.

## Judging new groups

No AI runs during a benchmark. Judging is a separate step, and only for what nobody has judged:

1. `bench/run.py --review <binary>` writes `review.md` in the benchmark cache: the rule above, then up to 40 unjudged groups and `(unused)` marks with their code, at most three copies of 40 lines each.
2. The judge reads that file and nothing else, and writes one line per item: id, a tab, the verdict, a tab, one sentence.
3. `bench/run.py --record <verdicts file>` checks every line and adds them to `labels.json`. One wrong line records nothing.
4. Run `--review` again until it says there is nothing to judge.

What gets judged: per project the top 10 `scan` groups, the top 5 template groups, and every `(unused)` mark.

## The file

- `top`: one line per group, `[project, label, kind, members, reason]`. A member is `[file, function name, lines]`, never a rank or a line number, so a label survives re-ranking and code moving inside a file.
- `unused`: one line per group member that `scan` marks `(unused)`, `[project, file, function name, right or wrong, reason]`. **right** means nothing in the repository refers to it, the claim `unused` makes. It does not mean safe to delete.

A group gets a label when it shares at least two members with it, and at least half of the smaller of the two. Re-pinning a project in `projects.tsv` makes some labels stale: read what the bench then lists.

## Judgements to spot-check

The figure moves most on these:

- **Snipe-IT presenters** (4 groups, act). Table column definitions repeated word for word. Read strictly as "option tables", all four would be not, and Snipe-IT would drop from 8 to 4.
- **Forked libraries** (BookStack's Lexical, act for two groups). The project edits the fork directly, so it counts as its own code.
- **Laravel framework** (all 10 act). Several span separately shipped packages that all depend on `Support`.


# Hand labels

`labels.json` says, for the groups at the top of `scan`, whether an agent asked to make the codebase simpler should act on them. **The labels are AI judgements, not a person's.** Spot-check them before quoting a figure as fact.

A second model, shown the rule but not the labels, checks a random sample of each judging pass, and where the two differ its answer is taken.

| Pass | First judge | Second judge | Sample | Disagreed |
|---|---|---|---|---|
| First 80 groups | | | 32 (4 random per project) | 3, all close calls |
| 185 items added with the Vue and TypeScript projects | Claude Sonnet 5.5 | Claude Opus 5.5 | 63 (up to 4 random per project) | 11, 5 of them close calls |

**Read the second pass's `act` labels as generous.** In its sample the second judge overturned 10 of the first judge's 32 `act` verdicts and 1 of its 29 `not`. The 122 items outside the sample keep the first judge's answer.

## The rule

Judge the group as listed, after reading every copy (at least three when there are more).

**act**: a maintainer would accept a change that removes the duplication. All of these hold:

1. The copies do the same job, not only have the same shape.
2. One shared piece (function, trait, parent method, component, data-driven loop) can take over the copies, or the large part they share, or a copy can simply be deleted.
3. The code gets shorter overall after paying for the shared piece and the calls to it: by about 10 lines or more, or by anything when a copy is just deleted.
4. The result is at least as easy to read: no more than about three differences to pass in, and no flags that switch whole branches on and off.

**not**: anything else. In particular:

- The same shape with a different meaning.
- Code the framework wants written out: relationship declarations, validation rule arrays, resource field lists, route or option tables.
- Code that must stay apart: database migrations, translations, generated or vendored files, copies kept for compatibility. Code taken from elsewhere that the project now edits as its own counts as its own. Separately shipped packages of one repository count as apart only when there is no common dependency the shared piece could live in.

When only part of a group passes (say two of five copies), label **act** if that part alone passes rule 3.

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


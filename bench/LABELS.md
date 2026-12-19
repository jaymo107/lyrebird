# Hand labels

`labels.json` says, for the groups at the top of `scan`, whether an agent asked to make the codebase simpler should act on them. **The labels are AI judgements, not a person's.** Spot-check them before quoting a figure as fact. A second model, shown the rule but not the labels, judged 32 of the 80 groups (4 random per project) and disagreed on 3, all close calls. Those 3 took its answer.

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

## The file

- `top`: one line per group, `[project, label, kind, members, reason]`. A member is `[file, function name, lines]`, never a rank or a line number, so a label survives re-ranking and code moving inside a file.
- `unused`: one line per group member that `scan` marks `(unused)`, `[project, file, function name, right or wrong, reason]`. **right** means nothing in the repository refers to it, the claim `unused` makes. It does not mean safe to delete.

A group gets a label when it shares at least two members with it, and at least half of the smaller of the two. Re-pinning a project in `projects.tsv` makes some labels stale: read what the bench then lists.

## Judgements to spot-check

The figure moves most on these:

- **Snipe-IT presenters** (4 groups, act). Table column definitions repeated word for word. Read strictly as "option tables", all four would be not, and Snipe-IT would drop from 8 to 4.
- **Forked libraries** (BookStack's Lexical, act for two groups). The project edits the fork directly, so it counts as its own code.
- **Laravel framework** (all 10 act). Several span separately shipped packages that all depend on `Support`.


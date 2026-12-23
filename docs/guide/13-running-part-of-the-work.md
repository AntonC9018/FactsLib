# 13. Running part of the work

## Closures

A **closure** is everything reachable from some facts in one direction: downstream, what is made
from them, or upstream, what they were made from. This runs only what `ion.pdf` affects:

```csharp
await run.ExecuteAll(new ExecuteAllOptions
{
    Rules =
    [
        rules.Split.RunWith(ThesisJobs.Split, chunkSize: 10),
        rules.Classify.RunWith(ThesisJobs.Classify, chunkSize: 100),
        rules.Attribute.RunWith(ThesisJobs.Attribute, chunkSize: 10),
    ],
    Closure = Closure.Downstream(Pdf.NewKey("ion.pdf")),
    Progress = progress,
}, ct);
```

- The host finds the starting facts itself, for example with a database query for "everyone in group
  IA2201".
- A closure changes only which jobs are returned. A job in it still reads all of its inputs, and a
  stale job outside it still blocks.
- It is worked out again for each rule, so it includes the pages that `split` just made.
- Downstream, it includes jobs that never ran but would read one of the facts.
- It works in the same way for queries about jobs. A rescan takes none.

A pass can also be limited to some rules. The others are listed in `WithoutRules`, so that none is
forgotten:

```csharp
Rules = [rules.Split.RunWith(ThesisJobs.Split, chunkSize: 10)],
WithoutRules = [rules.Classify, rules.Attribute],
```

## A loop of your own

`ExecuteAll` uses only public calls. For another order, or one rule, write the loop:

```csharp
await using (var run = await year.StartRun(ct))
{
    await using var frontier = await run.Frontier(rules.Classify, new FrontierOptions
    {
        BlockingMode = BlockingMode.Possible,
        Closure = Closure.Downstream(Pdf.NewKey("ion.pdf")),
    }, ct);
    while (await frontier.Claim(settings.ChunkSizes.Classify, ct) is { } chunk)
    {
        await using (chunk)
        {
            await ThesisJobs.Classify(chunk, ct);
            await chunk.Finish(ct);
        }
    }
    await run.Finish(ct);
}
```

The frontier is the list of jobs to run. It is read once, when it is opened. Each claim checks its
jobs again and leaves out those that no longer need to run. Jobs that become stale later are found
by the next frontier.

`chunk.Finish(ct)` saves the results. Without it, which is what happens when an exception escapes,
the results so far are still saved, and the remaining jobs are cancelled.

Run rules in the order they depend on each other. A rule that comes too early finds its jobs blocked
and leaves them out, without an error. `ExecuteAll` avoids this mistake.

## Options

| Option | Values |
| --- | --- |
| `FailedJobs` | `ExcludeFailedInRun` (default): try failed jobs once in each run. `ExcludeAllFailed`. `Include` |
| `BlockedJobs` | `Exclude` (default). `Include`: run them anyway, except those their [rule](07-set-lookups.md) blocks |
| `BlockingMode` | What counts as blocking, see below |

`Include` also returns the jobs that their rule blocks, with the reason, but they cannot be claimed.

### Blocking mode

A set lookup may find more facts later. Say the ZIP of a student collects pages from all PDFs, and
one PDF has not been split yet. None of its pages exist, so nothing the ZIP reads is stale. Should
the ZIP wait?

| Mode | Waits for |
| --- | --- |
| `Current` (default) | Stale jobs behind the facts it would read now |
| `Possible` | Also unfinished jobs that could still lead to a match, unless they are stuck behind a failure |
| `PossibleWithFailed` | Those too |

With `Possible`, the ZIP waits for the split, but one unreadable scan does not hold up every
student. A rule can require a mode for one lookup with `BlockedBy`. The stricter of the rule's and
the query's applies.

The two `Possible` modes ask once for each kind searched whether any job that leads to it is
unfinished, whichever rule it belongs to. So they cannot tell that the unsplit PDF belongs to
another student.

## Progress

`ExecuteAll` calls the `Progress` handler given in `ExecuteAllOptions` at the start and end of each
rule and chunk, with numbers for the run, the rule and the chunk. When a rule starts, its jobs are
counted:

| Count | Meaning |
| --- | --- |
| To run | Will be claimed |
| Unchanged | Something it read has a new version in this run, but with the same projection |
| Blocked | See above |
| Failed before | Left out by the `FailedJobs` option |
| Up to date | The rest |

- "Unchanged" shows where propagation stopped. Jobs further below count as up to date.
- Accepted, rejected and failed jobs are counted at the end of a chunk, because a result may be
  rejected until then.
- The number of chunks left is an estimate. The run has no expected total, because the first rules
  decide how much work the later ones have.

A loop of your own reads the numbers of its rule and chunk from the frontier.

Next: [Collisions](14-collisions.md)

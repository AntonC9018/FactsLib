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
- It can start at several facts. `Downstream` and `Upstream` also take a list of keys, as
  `FactKey` if their kinds differ.
- A starting fact that does not exist leads to nothing, so nothing runs. This is not an error. After
  a typing mistake in a key, the [numbers](#progress) show that there was nothing to do.
- Downstream of a retracted fact are the jobs that read it, so they can still run. A job that failed
  because it found several facts read none of them. So after one of them is retracted, start at the
  one that is left, or at the anchor of the job.
- A rescan takes no closure.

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
        Closure = Closure.Downstream(Pdf.NewKey("ion.pdf")),
        BlockedBy = BlockingJobs.OfCurrentFacts | BlockingJobs.CanAddFacts,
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

Without options, `run.Frontier(rules.Classify, ct)` takes all jobs of the rule.

`chunk.Finish(ct)` saves the results. Without it, which is what happens when an exception escapes,
the results so far are still saved, and the remaining jobs are cancelled.

Run rules in the order they depend on each other. A rule that comes too early finds its jobs blocked
and leaves them out, without an error. `ExecuteAll` avoids this mistake.

## Options

`ExecuteAllOptions` and `FrontierOptions` have these in common:

| Option | Meaning |
| --- | --- |
| `Closure` | Only the jobs in it run. By default, all do |
| `FailedJobs` | Which failed jobs to try again |
| `BlockedBy` | Which unfinished jobs to wait for |

### Failed jobs

| `FailedJobs` | What happens to a failed job |
| --- | --- |
| `ExcludeFailedInRun` (default) | It is tried once in each run, and again if something it depends on changes |
| `ExcludeAllFailed` | It is left out until something it depends on changes, or a user [asks for it](12-corrections.md) |
| `Include` | It is tried once in each pass or frontier, also if nothing changed |

The first two treat a job that was cancelled or whose result was rejected earlier in the same run
like one that failed in it: it is left out while nothing it depends on has changed. A result is
mostly rejected because something did, so the same run tries that job again. The next run tries
every job that was cancelled or rejected.

### Which jobs block

A set lookup may find more facts later. Say that each student with a supervisor gets a package, and
one final ZIP collects all packages:

| Student | Package |
| --- | --- |
| Maria | Made, but her supervisor was corrected since |
| Ion | Not made yet |
| Dan | Its job failed |
| Ana | Cannot be made, because she has no supervisor |

The ZIP would read only Maria's package now. The others do not exist, so nothing it reads is stale
because of them. `BlockedBy` says which of them it waits for:

| `BlockingJobs` | The ZIP waits for | Here |
| --- | --- | --- |
| `OfCurrentFacts` (default) | Unfinished jobs behind the facts it would read now | Maria |
| `CanAddFacts` | Jobs that can still run, and might add a fact it searches for | Ion |
| `Failed` | Jobs that might have added one, but failed or are stuck behind a failed job | Dan |
| `MissingFact` | Jobs that might add one, but that lack a fact, or are below such a job | Ana |

They are flags, so they can be joined:

```csharp
BlockedBy = BlockingJobs.OfCurrentFacts | BlockingJobs.CanAddFacts,
```

Now the ZIP waits for Maria and Ion, but one full disk does not hold up everyone. With
`BlockingJobs.None`, it is made from what there is.

A rule can ask for the same in the declaration of a lookup:

```csharp
zip.LookupSet(inputs => inputs.Packages)
    .BlockedBy(BlockingJobs.CanAddFacts);
```

- The flags of the lookup and of the option are joined. So an option can make a job wait for more
  than its rule asks for, but never for less. This is also true for the other
  [blocking conditions](07-set-lookups.md#blocking-conditions).
- The last three ask once for each kind searched whether any job that leads to it is unfinished,
  whichever rule it belongs to. They do not know what it will make. So the ZIP of one student, which
  collects pages from all PDFs, also waits for the unsplit PDF of another student.
- They are not saved. Changing them makes no job stale.

## Progress

`ExecuteAll` reports to `Progress` at the start and end of each rule and chunk, with numbers for the
run, the rule and the chunk:

```csharp
public sealed class ConsoleProgress : IProgress<RunProgress>
{
    public void Report(RunProgress progress)
    {
        var (run, rule) = (progress.Run, progress.Rule);
        Console.WriteLine(
            $"{progress.Step}: rule {run.RuleNumber} of {run.RuleCount}, {rule.Rule.Name}, " +
            $"{rule.SoFar.Accepted} of {rule.AtStart.ToRun} jobs");
    }
}
```

```text
RuleStarted: rule 2 of 3, classify, 0 of 120 jobs
ChunkStarted: rule 2 of 3, classify, 0 of 120 jobs
ChunkFinished: rule 2 of 3, classify, 100 of 120 jobs
```

- `progress.Step` is `RuleStarted`, `ChunkStarted`, `ChunkFinished` or
  `RuleFinished`.
- `Report` is called directly, in order, and the run waits for it. A `Progress<T>` of .NET
  passes the reports on to the synchronization context that it was created in, such as that of the
  user interface thread. Without one, as in most console programs, it passes them to the thread
  pool, where they can get out of order.
- If `Report` throws, the pass ends, as if the function of the rule had thrown. If that one throws,
  there are no more reports.
- A report never changes, so it can be kept.

When a rule starts, its jobs are counted in `AtStart`. With a closure, only the jobs in it count:

| Count | Meaning |
| --- | --- |
| `ToRun` | Will be claimed |
| `Unchanged` | Something it read has a new version in this run, but with the same projection |
| `Blocked` | See above |
| `SeveralFound` | A [lookup](06-lookups.md) finds several facts. Saved as failed without running |
| `FailedBefore` | Left out by the `FailedJobs` option |
| `UpToDate` | The rest |

- `Unchanged` shows where propagation stopped. Jobs further below count as up to date.
- Accepted, rejected and failed jobs are counted in `SoFar` at the end of a chunk, because a result
  may be rejected until then.
- `ChunksLeft` is an estimate. The run has no expected total, because the first rules decide how
  much work the later ones have.

A loop of your own reads the same numbers from `frontier.RuleProgress` and `frontier.ChunkProgress`.

Next: [Collisions](14-collisions.md)

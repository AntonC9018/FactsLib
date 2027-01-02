# 11. Queries

Queries need no run and change nothing.

```csharp
// Facts as they are now, not their old versions. `rules` is the ThesisRules of chapter 3.
Filter<PageOwner> ofIon = rules.PageOwners.Filter(owner => owner.Student == "Ion");
await using var owners = year.QueryCurrent(ofIon, ct);
await foreach (var owner in owners)
    Console.WriteLine($"{owner.Page.Pdf}, page {owner.Page.Number}");
```

- `QueryCurrent` returns the version that counts now, which is a correction entered by hand if
  there is one. Filters compare properties with constants or null, by `==` and `!=`, joined with
  `&&`, `||` and `!`. As in [lookups](06-lookups.md#missing-values), null equals null and differs
  from any value. Anything else in a filter is an error when you build. Use `QueryAllCurrent` when
  there is no filter. A filter can have at most 900 conditions and negations, and a longer one
  throws an `ArgumentException`.
- A filter is an object that any number of queries can use. Making one reads the expression, so keep
  a filter that you use often.
- A query returns a `QueryResult<T>`, which you must dispose. The build warns if you never do. If a
  method of yours returns one, its caller must dispose it. The same holds for the result of
  [publishing](10-publishing.md#the-facts-of-a-file).
- Its rows are read page by page while you enumerate it, and stay in memory and readable until you
  dispose it or the engine. After that, reading them throws. Copy what you want to keep longer with
  `GetValue()`.
- Enumerating a result again returns the same rows. Each page is read once, when it is first needed,
  so a later page shows what was saved until then. The partition must still be open.
- For `ConfigureAwait`, write `items.WithCancellation(ct).ConfigureAwait(false)` to enumerate a
  result, and `((IAsyncDisposable) items).ConfigureAwait(false)` to dispose it.
- The inputs of a chunk already stop working when the chunk ends, so that a forgotten task cannot go
  on.

## Jobs

```csharp
// Each job once, as it is now.
await using var jobs = year.QueryJobs(rules.Classify, JobStates.Failed | JobStates.Blocked, ct);
await foreach (var job in jobs)
    Console.WriteLine($"{job.Inputs.Page.Key}: {job.State}, {job.Reasons}, {job.Error}");
```

- It finds the jobs that are in any of the [states](05-staleness.md#the-other-states) you name. A
  job can be in several, such as stale and failed, and `job.State` has all of them.
- `JobStates.Blocked` stands for `BlockedByMissingFact` and `BlockedByJobAbove` together.
- Only the key of a job's anchor can be read from its `Inputs`. Reading another input throws.
- A filter on the key of the anchor narrows it, also to a single job:
  `rules.Classify.Filter(inputs => inputs.Page.Key.Pdf == "ion.pdf")` goes after the states.
- `QueryJobs(states, ct)` finds the jobs of all rules. Those have no `Inputs`, but `job.Job` names
  the rule and the key.
- The jobs are found once, when the first page is read.

`QueryJobDetails` takes the same arguments, and also tells what changed and what blocks a job. That
takes longer, so use it for the jobs that somebody looks at:

```csharp
await using var stale = year.QueryJobDetails(rules.Attribute, JobStates.Stale, ct);
await foreach (var job in stale)
{
    foreach (InputChange change in job.Changes)
        Console.WriteLine($"{job}: {change}");           // a fact as it was read before, and now
    foreach (MissingInput missing in job.MissingInputs)
        Console.WriteLine($"{job} needs {missing}");     // for example the pages without a type
    foreach (JobReference above in job.JobsAbove)
        Console.WriteLine($"{job} is below {above}");    // only those right above it
}
```

`change.Before` and `change.After` are null for a fact that was not there, and
`change.After?.As<Classification>()` reads the others. The details of an error, such as its stack
trace, are in `job.ErrorDetails`.

A job can be `BlockedByJobAbove` although `JobsAbove` and `MissingInputs` are empty. It then waits
for jobs that might add a fact, because its rule
[asks for that](13-running-part-of-the-work.md#which-jobs-block).

## History

```csharp
// Every attempt of one job, the newest first.
Filter<ClassifyInputs> ofPage = rules.Classify.Filter(
    inputs => inputs.Page.Key.Pdf == "ion.pdf" && inputs.Page.Key.Number == 2);
await using var attempts = year.QueryAttempts(rules.Classify, ofPage, ct);
await foreach (var attempt in attempts)
    Console.WriteLine($"{attempt.StartedAt}: {attempt.Ending}, {attempt.Error}");

// The last five runs, with all that the jobs of each did.
await using var runs = year.QueryRuns(ct);
await foreach (var run in runs.Take(5))
{
    Console.WriteLine($"{run.StartedAt}: {run.Ending}");
    await using var ofRun = year.QueryAttempts(run.Id, ct);
    await foreach (var attempt in ofRun)
        Console.WriteLine($"    {attempt}");
}
```

- `Ending` is null for an attempt that still runs, and for a run that is open.
- Attempts of jobs that are gone by now are there too.
- Without a filter, `QueryAttempts(rules.Classify, ct)` returns the attempts of all jobs of the
  rule.

## Reports

These list things that may need attention. They are worked out when asked for, never saved:

| Report | Lists |
| --- | --- |
| `QueryChangedFiles` | Files [changed or missing on disk](09-files.md) |
| `QueryManualEntries` | All facts [entered by hand](12-corrections.md) |
| `QueryOutdatedManualEntries` | Manual entries whose [jobs changed their mind][12] |
| `QueryCollisions` | Facts that [several jobs output](14-collisions.md) |

[12]: 12-corrections.md#when-the-job-changes-its-mind

The last three are of one fact kind, and take a filter like `QueryCurrent`. Of a retracted fact only
the key is known, so a filter on anything else leaves out such entries. A filter of collisions can
use only the key.

## Why a job ran

```csharp
await using var attempts = year.QueryAttemptDetails(rules.Classify, ofPage, ct);
await foreach (var attempt in attempts)
{
    Console.WriteLine($"{attempt.StartedAt}: {attempt.Reasons}");
    foreach (InputChange change in attempt.Changes)
        Console.WriteLine($"    {change}");
}
```

`Reasons` are [those of a stale job](05-staleness.md#why-a-job-is-stale), such as `InputsChanged`.
The engine compares what the attempt read, and its rule's version, with those of the attempt before
it. Nothing extra is saved for this.

## Where a fact came from

`QueryLineage` returns a graph of everything a fact was made from. It is not generic, because it
holds facts of every kind; `Fact.As<T>()` reads one of them.

```csharp
class Lineage : IDisposable
{
    public LineageFact Start { get; }
    public IReadOnlyList<LineageFact> Facts { get; }
    public IReadOnlyList<LineageJob> Jobs { get; }   // each after the jobs it depends on
}
class LineageFact
{
    public Accessor Fact { get; }
    public LineageJob? MadeBy { get; }               // null if recorded or entered by hand
    public bool IsManual { get; }
}
class LineageJob
{
    public JobReference Job { get; }                 // its rule and the key of its anchor
    public AttemptId Attempt { get; }
    public IReadOnlyList<LineageRead> Reads { get; }
}
class LineageRead
{
    public string Input { get; }                     // such as "Pages"
    public IReadOnlyList<LineageFact> Facts { get; } // empty if it found nothing
}
```

Say `ion.pdf` has three pages. OCR misread the name on page 1, so the user typed in "Ion". Pages 2
and 3 have no name. Why does page 3 belong to Ion?

```mermaid
graph LR
    pdf[Pdf ion.pdf] --> split([split])
    split --> p1[Page 1] & p2[Page 2] & p3[Page 3]
    p2 --> classify2([classify]) --> c2[Classification 2]
    p3 --> classify3([classify]) --> c3[Classification 3]
    c1[Classification 1, by hand]
    pdf & p1 & p2 & p3 & c1 & c2 & c3 --> attribute([attribute])
    attribute --> owner[PageOwner 3]
```

```csharp
var thirdPage = PageOwner.NewKey(new PageKey("ion.pdf", 3));
using var graph = await year.QueryLineage(thirdPage, ct);
if (graph is null)
    return;   // there is no such fact

Console.WriteLine($"{graph.Start} is {graph.Start.Fact.As<PageOwner>().Student}'s");

foreach (var job in graph.Jobs)
{
    Console.WriteLine(job);
    foreach (var read in job.Reads)
        Console.WriteLine($"    {read}");
}

foreach (var fact in graph.Facts.Where(fact => fact.MadeBy is null))
    Console.WriteLine($"{fact} was {(fact.IsManual ? "entered by hand" : "recorded")}");
```

```text
PageOwner(ion.pdf, 3) is Ion's
split(ion.pdf)
    Pdf: Pdf(ion.pdf)
classify(ion.pdf, 2)
    Page: Page(ion.pdf, 2)
classify(ion.pdf, 3)
    Page: Page(ion.pdf, 3)
attribute(ion.pdf)
    Pdf: Pdf(ion.pdf)
    Pages: Page(ion.pdf, 1), Page(ion.pdf, 2), Page(ion.pdf, 3)
    Classifications: Classification(ion.pdf, 1), Classification(ion.pdf, 2), Classification(ion.pdf, 3)
Pdf(ion.pdf) was recorded
Classification(ion.pdf, 1) was entered by hand
```

- It starts from the fact's current version. From there it shows the versions each job really read,
  even if newer ones exist now.
- A job that ran again with the same result made no new version. So the graph has the attempt that
  first made the value, and what that one read.
- The job that classified page 1 is missing, because nothing read its result.
- A job appears once for each of its attempts whose results were used.
- Like the result of a query, you must dispose it, and its facts cannot be read after that.

The same graph depth first, from the fact back to what it came from. A fact version is one object in
the graph, so a set is enough to visit each once:

```csharp
Walk(graph.Start, seen: []);

static void Walk(LineageFact fact, HashSet<LineageFact> seen, int depth = 0)
{
    var indent = new string(' ', depth * 4);
    if (!seen.Add(fact))
    {
        Console.WriteLine($"{indent}{fact}, seen above");
        return;
    }

    var origin = fact.MadeBy is { } job ? $"made by {job.Job.Rule.Name}"
        : fact.IsManual ? "entered by hand" : "recorded";
    Console.WriteLine($"{indent}{fact}, {origin}");

    foreach (var read in fact.MadeBy?.Reads ?? [])
        foreach (var input in read.Facts)
            Walk(input, seen, depth + 1);
}
```

```text
PageOwner(ion.pdf, 3), made by attribute
    Pdf(ion.pdf), recorded
    Page(ion.pdf, 1), made by split
        Pdf(ion.pdf), seen above
    Page(ion.pdf, 2), made by split
        Pdf(ion.pdf), seen above
    Page(ion.pdf, 3), made by split
        Pdf(ion.pdf), seen above
    Classification(ion.pdf, 1), entered by hand
    Classification(ion.pdf, 2), made by classify
        Page(ion.pdf, 2), seen above
    Classification(ion.pdf, 3), made by classify
        Page(ion.pdf, 3), seen above
```

## What is saved

Nothing. Lineage follows the observations: each version names the attempt that made it, and the
attempt's observations name the versions it read.

Next: [Corrections and reruns](12-corrections.md)

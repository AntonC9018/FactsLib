# 11. Queries

Queries need no run and change nothing.

```csharp
// Facts as they are now, not their old versions.
await using var owners = year.QueryCurrent<PageOwner>(o => o.Student == "Ion", ct);
await foreach (var owner in owners)
    Console.WriteLine($"{owner.Page.Pdf}, page {owner.Page.Number}");

// Each job once, as it is now. Only the key of its anchor can be read from its inputs.
await using var jobs = year.QueryJobs(rules.Classify, JobStates.Failed | JobStates.Blocked, ct);
await foreach (var job in jobs)
    Console.WriteLine($"{job.Inputs.Page.Key}: {job.State}, {job.Reason}, {job.Error}");

// The history of one job: every time it was tried.
var page = Page.NewKey(new PageKey("ion.pdf", 2));
await using var attempts = year.QueryAttempts(rules.Classify, page, ct);
await foreach (var attempt in attempts)
    Console.WriteLine($"{attempt.StartedAt}: {attempt.Result}, {attempt.Error}");
```

- `QueryCurrent` returns the version that counts now, which is a correction entered by hand if
  there is one. Filters compare properties with constants or null, by `==` and `!=`, joined with
  `&&`, `||` and `!`. As in [lookups](06-lookups.md#missing-values), null equals null and differs
  from any value. Anything else in a filter is an error when you build. Use `QueryAllCurrent` when
  there is no filter. A filter can have at most 900 conditions and negations, and a longer one
  throws an `ArgumentException`.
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
- There are also `QueryRuns` and `QueryRunAttempts` for the runs of a partition and the attempts of
  a run, and a query for one attempt by its id.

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

The engine compares what the attempt read, and its rule's versions, with those of the attempt
before it. Nothing extra is saved for this.

## Where a fact came from

`Lineage` returns a graph of everything a fact was made from. It is not generic, because it holds
facts of every kind; `As<T>` reads one of them.

```csharp
class Lineage
{
    public LineageFact Start { get; }
    public IReadOnlyList<LineageFact> Facts { get; }
    public IReadOnlyList<LineageJob> Jobs { get; }   // each after the jobs it depends on
}
class LineageFact
{
    public string Kind { get; }
    public LineageJob? MadeBy { get; }               // null if recorded or entered by hand
    public bool IsManual { get; }
    public Accessor<T> As<T>();
}
class LineageJob
{
    public string Rule { get; }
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
if (await year.Lineage(PageOwner.NewKey(new PageKey("ion.pdf", 3)), ct) is { } graph)
{
    Console.WriteLine($"{graph.Start} is {graph.Start.As<PageOwner>().Student}'s");

    foreach (var job in graph.Jobs)
    {
        Console.WriteLine(job);
        foreach (var read in job.Reads)
            Console.WriteLine($"    {read.Input}: {string.Join(", ", read.Facts)}");
    }

    foreach (var fact in graph.Facts.Where(f => f.MadeBy == null))
        Console.WriteLine($"{fact} was {(fact.IsManual ? "entered by hand" : "recorded")}");
}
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
    Classifications: Classification(ion.pdf, 1), Classification(ion.pdf, 2), ...
Pdf(ion.pdf) was recorded
Classification(ion.pdf, 1) was entered by hand
```

- It starts from the fact's current version, and is null if there is none. From there it shows the
  versions each job really read, even if newer ones exist now.
- The job that classified page 1 is missing, because nothing read its result.
- A job that ran twice appears twice if results of both runs were used.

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

    var origin = fact.MadeBy is { } job ? $"made by {job.Rule}"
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

# 11. Queries

Queries need no run and change nothing.

```csharp
// Facts as they are now, not their old versions.
foreach (var owner in year.Current<PageOwner>(o => o.Student == "Ion"))
    Console.WriteLine($"{owner.Page.Pdf}, page {owner.Page.Number}");

// Each job once, as it is now. Only the key of its anchor can be read from its inputs.
foreach (var job in year.Jobs(rules.Classify, JobStates.Failed | JobStates.Blocked))
    Console.WriteLine($"{job.Inputs.Page.Key}: {job.State}, {job.Reason}, {job.Error}");

// The history of one job: every time it was tried.
foreach (var attempt in year.Attempts(rules.Classify, new PageKey("ion.pdf", 2)))
    Console.WriteLine($"{attempt.StartedAt}: {attempt.Result}, {attempt.Error}");
```

- `Current` returns the version that counts now, which is a correction entered by hand if there is
  one. Filters compare properties with constants, joined with `&&` and `||`.
- Results come page by page and stay readable afterwards, even after the engine is closed. Only the
  inputs of a chunk stop working, when the chunk ends, so that a forgotten task cannot go on.
- There are also queries for the runs of a partition, the attempts of a run and one attempt by its
  id.

## Reports

These list things that may need attention. They are worked out when asked for, never saved:

| Report | Lists |
| --- | --- |
| Files | Files [changed or missing on disk](09-files.md) |
| Drift | Manual entries whose [jobs now say something else](12-corrections.md), and [damaged](18-damaged-data.md) facts |
| Manual entries | All facts entered by hand |
| Collisions | Facts that [several jobs output](14-collisions.md) |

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
if (year.Lineage<PageOwner>(new PageKey("ion.pdf", 3)) is { } graph)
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

# C# API, draft for v1

The thesis pipeline written against the planned API: split each PDF into pages, classify each page,
then work out which student each page belongs to. [facts.h](facts.h) holds the C functions
underneath. The reasons are in the [ADRs](../adr).

## Facts

Plain classes or structs. `string?` may be missing, `Hash<T>` is private and `Fingerprint<T>` is not
stored readable (ADR 0011).

```csharp
[Fact] record Pdf([FactKey] string Path, FileContent File);
[Fact] record Page([FactKey] PageKey Key, FileContent Image);
[Fact] record Classification([FactKey] PageKey Page, DocType Type, string? Name);
[Fact] record PageOwner([FactKey] PageKey Page, string Student);

record struct PageKey(string Pdf, int Number);
enum DocType { Title = 1, Other = 2, Useless = 3 }
record struct Year(int Value);
```

## Rules

```csharp
record SplitInputs(Pdf Pdf);
record ClassifyInputs(Page Page);
record AttributeInputs(
    Pdf Pdf,
    FactCollection<Page> Pages,
    FactCollection<Classification> Classifications);

class ThesisRules
{
    public Rule<SplitInputs, Page[]> Split { get; }
    public Rule<ClassifyInputs, Classification> Classify { get; }
    public Rule<AttributeInputs, PageOwner[]> Attribute { get; }

    public ThesisRules(FactsBuilder facts)
    {
        facts.PartitionKey<Year>();
        facts.InputFolder("theses");
        facts.Kind<Pdf>();
        facts.Kind<Page>();
        facts.Kind<Classification>();
        facts.Kind<PageOwner>();

        Split = facts.Rule<SplitInputs, Page[]>("split", version: 1);
        Split.Anchor(i => i.Pdf);

        Classify = facts.Rule<ClassifyInputs, Classification>("classify", version: 1);
        Classify.Anchor(i => i.Page);

        Attribute = facts.Rule<AttributeInputs, PageOwner[]>("attribute", version: 1);
        Attribute.Anchor(i => i.Pdf);
        Attribute.LookupSet(i => i.Pages)
            .Where((i, p) => p.Key.Pdf == i.Pdf.Path)
            .BlockedIfEmpty();
        Attribute.LookupSet(i => i.Classifications)
            .Match(i => i.Pages)
            .BlockedIfUnmatched();
    }
}
```

## Opening

The connection string may hold a password. Closing the engine closes everything opened from it.

```csharp
var facts = new FactsBuilder();
var rules = new ThesisRules(facts);

using var engine = facts.Open(connectionString);
if (engine.NeedsMigration)
    engine.Migrate();

using var year = engine.OpenPartition(
    new Year(2026), PartitionMode.OpenOrCreate, folders => folders["theses"] = scans);
```

## Recording inputs

`InputFile` hashes the file, or reuses the old hash when size and modification time are unchanged
(ADR 0016).

```csharp
// Everything in the folder: PDFs that are gone are retracted.
year.Rescan(Directory.EnumerateFiles(scans, "*.pdf")
    .Select(path => Path.GetFileName(path))
    .Select(name => new Pdf(name, year.InputFile("theses", name, ct))));

// Or only what changed.
year.Record(new Pdf("ion.pdf", year.InputFile("theses", "ion.pdf", ct)));
year.Retract<Pdf>("old.pdf");
```

## Running everything

`ExecuteAll` goes through the rules in dependency order, whatever order they are listed in here (ADR
0021). Leaving out a rule that has work is an error before anything runs. Progress handlers are not
shown.

The host keeps the chunk sizes in its own settings: how many jobs to run before saving.

```csharp
record ThesisSettings(ChunkSizes ChunkSizes);
record ChunkSizes(int Split, int Classify, int Attribute);

using (var run = year.StartRun())
{
    await run.ExecuteAll(pass =>
    {
        pass.Run(rules.Split, settings.ChunkSizes.Split, ThesisJobs.Split);
        pass.Run(rules.Classify, settings.ChunkSizes.Classify, ThesisJobs.Classify);
        pass.Run(rules.Attribute, settings.ChunkSizes.Attribute, ThesisJobs.Attribute);
    }, ct);
    run.Finish();
}
```

## Running with a plain loop

```csharp
using (var run = year.StartRun())
{
    using var frontier = run.Frontier(rules.Classify, new FrontierOptions
    {
        BlockingMode = BlockingMode.Possible,
        Closure = Closure.Downstream<Pdf>("ion.pdf"),
    });
    while (frontier.Claim(settings.ChunkSizes.Classify, ct) is { } chunk)
    {
        using (chunk)
        {
            await ThesisJobs.Classify(chunk, ct);
            chunk.Finish();
        }
    }
    run.Finish();
}
```

## Jobs

`job.Inputs` is an `Accessor<T>`: each property reads one item from the engine's memory. Text
stays UTF-8 until `ToString`, and `Value` builds the whole plain object.

An accessor holds no data, only where to find it: a reference to the C# object that owns the native
pointer, then the numbers of the table, the row and the first property.

A job with many outputs returns an array. A forgotten result counts as a failure.

```csharp
public static async Task Split(Chunk<SplitInputs, Page[]> chunk, CancellationToken ct)
{
    foreach (var job in chunk.Jobs)
    {
        try
        {
            var pdf = job.Inputs.Pdf;
            var pages = new List<Page>();
            await foreach (var image in PdfImages.Read(pdf.File.OpenRead(), ct))
            {
                var number = pages.Count + 1;
                await using (var file = job.CreateFile($"{number}.png"))
                    await image.CopyToAsync(file, ct);
                pages.Add(new Page(
                    new PageKey(pdf.Path.ToString(), number),
                    job.OutputFile($"{number}.png", ct)));
            }
            job.Complete(pages.ToArray());
        }
        catch (InvalidDataException e)
        {
            job.Fail(e.Message);
        }
    }
}
```

Jobs of one chunk may run in parallel:

```csharp
public static Task Classify(Chunk<ClassifyInputs, Classification> chunk, CancellationToken ct) =>
    Parallel.ForEachAsync(chunk.Jobs, ct, async (job, ct) =>
    {
        var page = job.Inputs.Page;
        var (type, name) = await Ocr.Classify(page.Image.OpenRead(), ct);
        job.Complete(new Classification(page.Key.Value, type, name));
    });
```

Accessors compare by content, so `page.Key` finds the classification of the same page:

```csharp
public static Task Attribute(Chunk<AttributeInputs, PageOwner[]> chunk, CancellationToken ct)
{
    foreach (var job in chunk.Jobs)
    {
        var byPage = new Dictionary<Accessor<PageKey>, Accessor<Classification>>();
        foreach (var classification in job.Inputs.Classifications)
            byPage[classification.Page] = classification;

        string? student = null;
        var owners = new List<PageOwner>();
        foreach (var page in job.Inputs.Pages.SortedBy(p => p.Key.Number))
        {
            var classification = byPage[page.Key];
            if (classification.Name is { } name)
                student = name.ToString();
            if (student != null && classification.Type != DocType.Useless)
                owners.Add(new PageOwner(page.Key.Value, student));
        }
        job.Complete(owners.ToArray());
    }
    return Task.CompletedTask;
}
```

## Queries

Facts and jobs from a query stay readable after it ends. Only a chunk's accessors stop working, so
that a forgotten task cannot work on finished jobs.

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

`Current` returns the version that counts now, which is a correction entered by hand if there is
one.

### Where a fact came from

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

## Corrections and reruns

`Withdraw` and `RequestRerun` check the key's type when they run.

```csharp
year.Enter(new Classification(new PageKey("ion.pdf", 1), DocType.Title, "Ion"), note: "typo");
year.Withdraw<Classification>(new PageKey("ion.pdf", 1));
year.RequestRerun(rules.Classify, new PageKey("ion.pdf", 2), note: "bad OCR");
```

## Memory

- The engine returns every chunk and query page as an opaque `FactsData`, which C# wraps in one
  object and reads through C getters, about 3 ns per value. Every accessor, collection and
  `Utf8Text` refers to that object, and its finalizer frees the memory. No accessor can therefore
  read freed memory, whatever another thread does.
- `Finish` only marks the chunk as ended, which makes its accessors throw.
- Results go the other way through an opaque `FactsRows`, which generated code fills value by value.
- A computed property's lambda is called through one `[UnmanagedCallersOnly]` function, with a
  `GCHandle` to the lambda as its context. An exception becomes `facts_call_fail`.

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

```csharp
using (var run = year.StartRun())
{
    await run.ExecuteAll(pass =>
    {
        pass.Run(rules.Split, chunkSize: 10, ThesisJobs.Split);
        pass.Run(rules.Classify, chunkSize: 50, ThesisJobs.Classify);
        pass.Run(rules.Attribute, chunkSize: 100, ThesisJobs.Attribute);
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
    while (frontier.Claim(maxJobs: 50, ct) is { } chunk)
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

`job.Inputs` is a `FactAccessor<T>`: each property reads one item from the engine's memory. Text
stays UTF-8 until `ToString`, and `Value` builds the whole plain object.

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
        var byPage = new Dictionary<FactAccessor<PageKey>, FactAccessor<Classification>>();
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
foreach (var owner in year.Current<PageOwner>(o => o.Student == "Ion"))
    Console.WriteLine($"{owner.Page.Pdf}, page {owner.Page.Number}");

foreach (var job in year.Jobs(rules.Classify, JobStates.Failed | JobStates.Blocked))
    Console.WriteLine($"{job.Inputs.Page.Key}: {job.State}, {job.Reason}, {job.Error}");

foreach (var read in year.Lineage<PageOwner>(new PageKey("ion.pdf", 3)).Reads)
    Console.WriteLine($"{read.Job} read {read.Fact}");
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

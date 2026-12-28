# 1. Overview

FactsLib keeps results up to date without redoing work that a change did not affect.

The example in this guide processes scanned PDFs of student documents:

```mermaid
graph LR
    pdf[Pdf] --> split([split]) --> page[Page]
    page --> classify([classify]) --> classification[Classification]
    pdf & page & classification --> attribute([attribute]) --> owner[PageOwner]
```

- `split` makes an image of each page.
- `classify` runs OCR on one page, which is slow. It finds the type of the page and perhaps a name.
- `attribute` works out which student each page belongs to.

The boxes are **facts**: pieces of data the engine stores. The rounded ones are **rules**: your
code that makes facts from other facts. One execution of a rule, such as classifying page 2 of
`ion.pdf`, is a **job**.

## Who does what

The application that uses the engine is the **host**.

| Host | Engine |
| --- | --- |
| Declares the facts and rules | Saves the facts and their history |
| Says what changed outside, such as a new PDF | Finds the jobs that must run |
| Runs the jobs | Saves what each job read and made |

The engine never runs your jobs or interprets your data.

## A whole program

```csharp
var facts = new FactsBuilder();
var rules = new ThesisRules(facts);            // chapters 2 and 3

var options = new DatabaseOptions { Path = "theses.db" };
await using var engine = await facts.Open(options, new OpenHandlers
{
    OnMigrationNeeded = (migration, ct) => migration.Migrate(ct),        // the declarations changed
    OnFilesFolderMissing = (files, ct) => throw new DirectoryNotFoundException(files.Folder),
}, ct);

await using var year = await engine.OpenPartition(rules.Years, new Year(2026), new PartitionOptions
{
    Mode = PartitionMode.OpenOrCreate,
    InputFolders = { [rules.Theses] = scans },
}, ct);

using var changes = year.NewChangeSet();
changes.Record(new Pdf("ion.pdf", await year.InputFile(rules.Theses, "ion.pdf", ct)));
await changes.Save(ct);

await using (var run = await year.StartRun(ct))
{
    await run.ExecuteAll(new ExecuteAllOptions
    {
        Rules =
        [
            rules.Split.RunWith(ThesisJobs.Split, chunkSize: 10),
            rules.Classify.RunWith(ThesisJobs.Classify, chunkSize: 100),
            rules.Attribute.RunWith(ThesisJobs.Attribute, chunkSize: 10),
        ],
    }, ct);                                    // chapter 4
    await run.Finish(ct);
}
```

## What runs when

Say `ion.pdf` has three pages.

| What happened | Jobs that run |
| --- | --- |
| First run | 1 split, 3 classify, 1 attribute |
| Run again, nothing changed | None |
| Page 2 was scanned again, and now a name can be read | 1 split, 1 classify, 1 attribute |
| Page 2 was scanned again, with the same type and name | 1 split, 1 classify |

Pages 1 and 3 have the same images as before, so they are not classified again. In the last case
`attribute` does not run either: it depends only on the type and the name, and they are the same.
This is called **early cutoff**.

Next: [Facts](02-facts.md)

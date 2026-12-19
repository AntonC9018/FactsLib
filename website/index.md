---
layout: home
hero:
  name: FactsLib
  text: Rerun only what changed
  tagline: >-
    An embeddable engine that records what each step of your program read,
    and works out what must run again.
  actions:
    - theme: brand
      text: Read the guide
      link: /docs/guide/01-overview
    - theme: alt
      text: View on GitHub
      link: https://github.com/AntonC9018/FactsLib
features:
  - title: Stops early
    details: If a step runs again and gives the same result, nothing after it runs.
    link: /docs/guide/05-staleness
  - title: Survives crashes
    details: A crash costs at most one chunk of work, and nothing half done counts as finished.
    link: /docs/guide/04-running
  - title: Explains results
    details: See every fact a result was made from, and which step made each one.
    link: /docs/guide/11-queries
  - title: Accepts corrections
    details: Enter a value by hand. It stays when the step that made it runs again.
    link: /docs/guide/12-corrections
---

::: warning Not built yet
The design of the first version is finished, but there is no code to use yet. The guide describes how
it will work.
:::

## What it looks like

Split scanned PDFs into pages, read each page with OCR, then work out whose page it is:

```mermaid
graph LR
    pdf[Pdf] --> split([split]) --> page[Page]
    page --> classify([classify]) --> classification[Classification]
    pdf & page & classification --> attribute([attribute]) --> owner[PageOwner]
```

You declare the facts and rules, and write the code of each step. The engine finds the work:

```csharp
var changes = year.NewChangeSet();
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
    }, ct);
    await run.Finish(ct);
}
```

| What happened to a PDF with three pages | Jobs that run |
| --- | --- |
| First run | 1 split, 3 classify, 1 attribute |
| Nothing changed | None |
| Page 2 was scanned again, and now a name can be read | 1 split, 1 classify, 1 attribute |
| Page 2 was scanned again, with the same type and name | 1 split, 1 classify |

The core is written in Rust and stores everything in SQLite. C# is the first language it supports.

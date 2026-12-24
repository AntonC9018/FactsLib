# 7. Set lookups and blocking conditions

A page without a name belongs to the last student named before it, however far back. `attribute`
therefore needs every page of the PDF. A **set lookup** gives a job all the facts that match:

```csharp
var attribute = facts.Rule<AttributeInputs>().ProducingMany<PageOwner>()
    .Create("attribute", version: 1);
attribute.Anchor(i => i.Pdf)
    .InvalidatedWhenAnyOfTheseChange(p => p.Path);
attribute.LookupSet(i => i.Pages)
    .Where((i, p) => p.Key.Pdf == i.Pdf.Path)
    .InvalidatedWhenAnyOfTheseChange(p => p.Key)
    .BlockedIfEmpty();
attribute.LookupSet(i => i.Classifications)
    .Match(i => i.Pages)
    .InvalidatedWhenAnyOfTheseChange(c => new { c.Type, c.Name })
    .BlockedIfUnmatched();
Attribute = attribute;
```

`Match` finds the facts with the same key as the facts of an earlier input: here, the classification
of each page. It takes an expression only when a fact holds several such keys.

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
                student = name.GetValue();
            if (student != null && classification.Type != DocType.Useless)
                owners.Add(new PageOwner(page.Key.GetValue(), student));
        }
        job.Complete(owners.ToArray());
    }
    return Task.CompletedTask;
}
```

- Finding nothing, or one fact, is fine.
- The order is not guaranteed, so sort if it matters. For tests, the engine can be opened with a
  seed that shuffles every set the same way each time.
- A fact that matches several times is in the set once.
- Only `Match` can build on a set. `Where` cannot use a property of one, since the set has many
  values for it.

## Blocking conditions

`attribute` gives a wrong answer if it runs too early: without the classification of a title page,
the pages after it go to the previous student. A rule can say when its jobs must wait:

| Condition | The job is blocked while |
| --- | --- |
| A required lookup, such as `Submission` | It finds nothing |
| `BlockedIfEmpty` | The set is empty, such as when splitting failed |
| `BlockedIfUnmatched` | A fact has no match, such as a page without a classification |
| `BlockedBy(mode)` | More facts may still appear ([chapter 13](13-running-part-of-the-work.md)) |

```mermaid
graph LR
    p1[Page 1] --- c1[Classification 1]
    p2[Page 2] --- none[no classification: OCR failed]
    c1 & none --> attribute([attribute: blocked])
```

- An empty set has no unmatched facts, so the two conditions often go together.
- The report of a blocked job names what is missing.
- No option can make a job run against its rule's conditions, so your code can rely on them.
- A blocked job's old outputs stay current. If a student who left should disappear from them, let
  the lookup allow a missing student, so that the job runs again.

If a list could lack an item, say so in the data. `classify` outputs the type "useless" for a blank
page instead of nothing, so a missing classification always means "not done yet".

## Changing a condition

A condition says when a job runs, not what it reads. Adding one does not make every job run again.
Only a job that ran with a gap the rule now forbids, and which is still there, becomes stale and
blocked. A changed blocking mode leaves finished jobs alone.

## What is saved

One observation for each fact in the set, or one saying it was empty. The job is stale when a fact
joins or leaves the set, or when the projection of one changes. The engine can therefore tell which
page made it run again.

Next: [Removal](08-removal.md)

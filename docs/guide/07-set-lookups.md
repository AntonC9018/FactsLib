# 7. Set lookups and blocking conditions

A page without a name belongs to the last student named before it, however far back. `attribute`
therefore needs every page of the PDF. A **set lookup** gives a job all the facts that match:

```csharp
var attribute = facts.Rule<AttributeInputs>().ProducingMany<PageOwner>()
    .Create("attribute", version: 1);
attribute.Anchor(inputs => inputs.Pdf)
    .InvalidatedWhenAnyOfTheseChange(pdf => pdf.Path);
attribute.LookupSet(inputs => inputs.Pages)
    .Where((inputs, page) => page.Key.Pdf == inputs.Pdf.Path)
    .InvalidatedWhenAnyOfTheseChange(page => page.Key)
    .BlockedIfEmpty();
attribute.LookupSet(inputs => inputs.Classifications)
    .Match(
        inputs => inputs.Pages,
        (page, classification) => classification.Page == page.Key,
        match => match.BlockedIfUnmatched())
    .InvalidatedWhenAnyOfTheseChange(
        classification => new { classification.Type, classification.Name });
Attribute = attribute;
```

`Match` finds the facts that belong to the facts of an earlier set: here, the classification of each
page. `inputs.Classifications` is a `FactCollection<Classification>`:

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
        foreach (var page in job.Inputs.Pages.SortedBy(page => page.Key.Number))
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
- The order is not guaranteed, so sort if it matters. `SortedBy` copies only the order, not the
  facts. For tests, set `DatabaseOptions.ShuffleSeed`: it shuffles every set, the same way each
  time for the same seed and keys.
- Like other inputs, a set can be read until the chunk ends.

## Conditions

`Where` takes the [conditions of any lookup](06-lookups.md#conditions). It compares with constants
and with single earlier inputs. `Match` compares with the facts of an earlier set, one at a time.

- A fact is in the set if it meets every `Where` and every `Match`, and is in it once however often
  it matches.
- A match needs at least one comparison between the two facts. It can also check either one for
  null. Constants belong in `Where`.
- Each match is on its own. Two matches on one set can find different facts of it, so comparisons
  that must hold for the same fact go in one `Match`, joined with `&&`:

```csharp
review.LookupSet(inputs => inputs.Grades)
    .Match(
        inputs => inputs.Exams,
        (exam, grade) => grade.Course == exam.Course && grade.Year == exam.Year);
```

- If one match finds nothing, the lookup finds nothing.
- Compare something with `==` in each match. The engine searches by it, and a match that only uses
  `!=` checks every pair of facts.
- Two sets cannot be compared with each other.

## Blocking conditions

`attribute` gives a wrong answer if it runs too early: without the classification of a title page,
the pages after it go to the previous student. A rule can say when its jobs must wait:

| Condition | The job is blocked while |
| --- | --- |
| A required lookup, such as `Submission` | It finds nothing |
| `BlockedIfEmpty` | The set is empty, such as when splitting failed |
| `BlockedIfUnmatched` | A fact of the earlier set has no match, such as a page without a classification |
| `BlockedIfNullOrUnmatched` | The same, or a compared property of such a fact is null |
| `BlockedBy(mode)` | More facts may still appear ([chapter 13](13-running-part-of-the-work.md)) |

```mermaid
graph LR
    p1[Page 1] --- c1[Classification 1]
    p2[Page 2] --- none[no classification: OCR failed]
    c1 & none --> attribute([attribute: blocked])
```

- `BlockedIfUnmatched` and `BlockedIfNullOrUnmatched` belong to one match, in its last lambda.
  Without it, the match blocks nothing.
- With `BlockedIfUnmatched`, a fact with a null in a compared property needs no match.
- Only facts that the job gets count as matches. If a lookup takes only classifications of titles, a
  page with another type is unmatched.
- An empty set has no unmatched facts, so its lookup often needs `BlockedIfEmpty`.
- A set with one of these conditions cannot search with an optional input, also not through another
  set that it matches. Without the optional fact it could never find anything, so this is an error
  when the engine opens. Require the input, or remove the condition.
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

The properties compared in a match are always part of the projection. If the course of a grade is
corrected to that of another exam in the set, the job becomes stale, although its set has the same
facts.

Next: [Removal](08-removal.md)

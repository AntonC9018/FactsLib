# 3. Rules and jobs

A rule says which facts its jobs read and which kinds they output. Your code that does the work is
passed separately, when you run it.

## Declaring

A rule has a class for its inputs and a type for its output:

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
    public InputFolder Theses { get; }
    public PartitionKey<Year> Years { get; }
    public FactKind<PageOwner> PageOwners { get; }   // for filters, chapter 11

    public ThesisRules(FactsBuilder facts)
    {
        Years = facts.PartitionKey<Year>();
        Theses = facts.InputFolder("theses");
        facts.Kind<Pdf>();
        facts.Kind<Page>();
        facts.Kind<Classification>();
        PageOwners = facts.Kind<PageOwner>();

        var split = facts.Rule<SplitInputs>().ProducingMany<Page>()
            .Create("split", version: 1);
        split.Anchor(inputs => inputs.Pdf);
        Split = split;

        var classify = facts.Rule<ClassifyInputs>().Producing<Classification>()
            .Create("classify", version: 1);
        classify.Anchor(inputs => inputs.Page);
        Classify = classify;

        var attribute = facts.Rule<AttributeInputs>().ProducingMany<PageOwner>()
            .Create("attribute", version: 1);
        attribute.Anchor(inputs => inputs.Pdf)
            .InvalidatedWhenAnyOfTheseChange(pdf => pdf.Path);   // chapter 5
        attribute.LookupSet(inputs => inputs.Pages)              // chapter 7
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
    }
}
```

`Create` returns a `RuleBuilder`, which declares where the inputs come from. It converts to the
`Rule`, which runs the jobs.

The string is the rule's saved name. The version says which version of your code made a result:
raise it when the code changes, and all jobs of the rule run again.

## The anchor decides which jobs exist

Every rule names one **anchor**: there is one job for each current fact of that kind. The key of the
anchor fact is the key of the job.

```mermaid
graph LR
    p1[Page 1] --> j1([classify 1])
    p2[Page 2] --> j2([classify 2])
    p3[Page 3] --> j3([classify 3])
```

Recording a new page is therefore enough for its job to exist. Nobody lists jobs by hand, and the
engine knows about jobs that have never run.

- A rule without an anchor has one job for each partition.
- Every input needs an anchor or a lookup. One without either is an error when the engine opens, so
  a forgotten `Anchor` cannot turn many jobs into one.
- Jobs never come from combinations of two kinds. All other inputs are
  [lookups](06-lookups.md).
- To make jobs from either of two kinds, write two rules that output the same kind.
- If choosing the jobs needs your own logic, let one rule output facts for another to anchor on.
- A fact kind cannot depend on itself, even through other rules. This is checked when the engine
  opens.

## Outputs

The output call says how many facts a job makes:

| Call | Result |
| --- | --- |
| `Producing<Classification>` | Exactly one |
| `ProducingOptional<Classification>` | One or none |
| `ProducingMany<Page>` | Any number, also none |

A rule with several output kinds has a type for them, whose members follow the same pattern:

```csharp
[FactKind] record PdfInfo([FactKey] string Pdf, int PageCount);
record SplitOutputs(PdfInfo Info, Page[] Pages);
job.Complete(new SplitOutputs(info, pages));
```

The result of a job is accepted as a whole or not at all, and the
same key twice in one result is an error. The number of facts of each kind is checked when the job
completes. An output's key need not contain the key of its job.

The job groups its outputs, so the engine has no lists: there is no "pages of `ion.pdf`" fact. A
job that needs them all uses a [set lookup](07-set-lookups.md).

## What is saved

The declarations, so that a change is noticed the next time the engine opens
([chapter 17](17-changing-declarations.md)). Jobs are not saved: they follow from the anchor facts.

Each version of a derived fact also names its job:

| Version | Fact | Page | Type | Name | Made by |
| --- | --- | --- | --- | --- | --- |
| 5 | 5 | `ion.pdf`, 1 | Title | Ion | `classify`, fact 2 |

Next: [Running](04-running.md)

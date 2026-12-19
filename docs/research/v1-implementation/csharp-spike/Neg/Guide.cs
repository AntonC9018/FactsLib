using FactsLib;
using Microsoft.Extensions.Logging;

// ---- chapter 2 (verbatim) ----
[Fact] record Pdf([FactKey] string Path, FileContent File);
[Fact] record Page([FactKey] PageKey Key, FileContent Image);
[Fact] record Classification([FactKey] PageKey Page, DocType Type, string? Name);
[Fact] record PageOwner([FactKey] PageKey Page, string Student);

record struct PageKey(string Pdf, int Number);
enum DocType { Title = 1, Other = 2, Useless = 3 }
record struct Year(int Value);

// ---- chapter 3 (verbatim) ----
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
        Attribute.Anchor(i => i.Pdf)
            .DependsOn(p => p.Path);               // draft name, chapter 5
        Attribute.LookupSet(i => i.Pages)
            .Where((i, p) => p.Key.Pdf == i.Pdf.Path)
            .DependsOn(p => p.Key)
            .BlockedIfEmpty();                     // chapter 7
        Attribute.LookupSet(i => i.Classifications)
            .Match(i => i.Pages)
            .DependsOn(c => new { c.Type, c.Name })
            .BlockedIfUnmatched();
    }
}

// ---- chapter 4 job (verbatim; Ocr is a stub) ----
static class Ocr { public static Task<(DocType, string?)> Classify(Stream s, CancellationToken ct) => Task.FromResult<(DocType, string?)>((DocType.Title, "Ion")); }
class UnreadableImageException : Exception { }

static class ThesisJobs
{
    public static Task Classify(Chunk<ClassifyInputs, Classification> chunk, CancellationToken ct) =>
        Parallel.ForEachAsync(chunk.Jobs, ct, async (job, ct) =>
        {
            try
            {
                var page = job.Inputs.Page;
                var (type, name) = await Ocr.Classify(page.Image.OpenRead(), ct);
                job.Complete(new Classification(page.Key.Value, type, name));
            }
            catch (UnreadableImageException e)
            {
                job.Fail(e.Message);
            }
        });

    // ---- chapter 7 job (verbatim) ----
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
}

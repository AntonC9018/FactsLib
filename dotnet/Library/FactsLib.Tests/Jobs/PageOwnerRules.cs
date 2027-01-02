namespace FactsLib.Tests;

/// <summary>The rules that find the owner of each page, from chapters 3, 4 and 7 of the guide.</summary>
internal sealed class PageOwnerRules
{
    internal const string Ion = "ion.pdf";

    private readonly ThesisRules _pages;

    private PageOwnerRules(FactsBuilder facts, int classifyVersion)
    {
        _pages = new ThesisRules(facts, classifyVersion);
        Attribute = AttributeRule.Declare(facts);
    }

    internal Rule<SplitInputs, ScanPage[]> Split => _pages.Split;

    internal Rule<ClassifyInputs, Classification> Classify => _pages.Classify;

    internal Rule<AttributeInputs, PageOwner[]> Attribute { get; }

    internal static PageOwnerRules Declare(FactsBuilder facts) => new(facts, classifyVersion: 1);

    internal static PageOwnerRules DeclareWithNewClassify(FactsBuilder facts) => new(facts, classifyVersion: 2);

    internal static Task<RuleDatabase<PageOwnerRules>> CreateDatabase() =>
        RuleDatabase<PageOwnerRules>.Create(Declare);

    internal static FactKey<ScanPage, PageKey> Page(int number) => ScanPage.NewKey(new PageKey(Ion, number));
}

internal static class PageOwnerJobs
{
    /// <summary>Goes through all rules once, in a run of its own.</summary>
    /// <param name="database">The database.</param>
    /// <param name="failing">The number of the page that <c>classify</c> fails on, if any.</param>
    internal static Task RunAll(this RuleDatabase<PageOwnerRules> database, int? failing = null)
    {
        var rules = database.Declarations;
        return database.RunOnce(
            rules.Split.RunWith(ThesisJobs.Split, chunkSize: 10),
            rules.Classify.RunWith(Classify, chunkSize: 10),
            rules.Attribute.RunWith(AttributeRule.Run, chunkSize: 10));

        Task Classify(Chunk<ClassifyInputs, Classification> chunk, CancellationToken ct)
        {
            foreach (var job in chunk.Jobs)
            {
                if (job.Inputs.Page.Key.Number == failing)
                {
                    job.Fail("OCR crashed", new InvalidOperationException("no text"));
                }
                else
                {
                    var page = job.Inputs.Page.Key.GetValue();
                    job.Complete(new Classification(page, DocType.Title, Name: null, Count: null));
                }
            }
            return Task.CompletedTask;
        }
    }

    internal static async Task EnterName(this RuleDatabase<PageOwnerRules> database, int page, string name)
    {
        using var changes = database.Partition.NewChangeSet();
        var key = new PageKey(PageOwnerRules.Ion, page);
        changes.AddManualEntry(new Classification(key, DocType.Title, name, Count: null));
        await changes.Save(TestContext.Current.CancellationToken);
    }
}

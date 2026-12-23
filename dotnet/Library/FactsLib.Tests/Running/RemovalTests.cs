namespace FactsLib.Tests;

/// <summary>Chapter 8 of the guide.</summary>
public sealed class RemovalTests
{
    private const string Ion = "ion.pdf";

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private static async Task<RuleDatabase<ThesisRules>> CreateDatabase()
    {
        var database = await ThesisRules.CreateDatabase();
        var ion = new Scan(Ion, PageCount: 10);
        var ada = new Scan("ada.pdf", PageCount: 1);
        await database.Record(ion, ada);
        await RunBoth(database);
        return database;
    }

    private static Task RunBoth(RuleDatabase<ThesisRules> database)
    {
        var rules = database.Declarations;
        return database.RunOnce(
            rules.Split.RunWith(ThesisJobs.Split, chunkSize: 10),
            rules.Classify.RunWith(ThesisJobs.Classify, chunkSize: 10));
    }

    private static async Task Retract(RuleDatabase<ThesisRules> database, string path)
    {
        using var changes = database.Partition.NewChangeSet();
        changes.Retract(Scan.NewKey(path));
        await changes.Save(Ct);
    }

    /// <summary>
    /// Asserts how many pages of the scan are current, that each has a classification, and that the views show the same.
    /// </summary>
    private static async Task AssertPages(RuleDatabase<ThesisRules> database, string path, int count)
    {
        var numbers = Enumerable.Range(start: 1, count);
        var pages = await database.ReadCurrent<ScanPage>();
        Assert.Equal(
            expected: numbers,
            actual: pages.Where(page => page.Key.Pdf == path)
                .Select(static page => page.Key.Number)
                .Order());
        Assert.Equal(expected: pages, actual: database.ReadPagesInView());

        var classifications = await database.ReadCurrent<Classification>();
        var classified = classifications.Select(static c => c.Page)
            .ToList();
        var pageKeys = pages.Select(static page => page.Key)
            .ToHashSet();
        Assert.Equal(expected: pageKeys, actual: classified.ToHashSet());
        Assert.Equal(expected: classified, actual: database.ReadClassifiedPagesInView());
    }

    private static int CountRetractions(RuleDatabase<ThesisRules> database, int kind)
    {
        var sql = $"SELECT COUNT(*) FROM facts_k{kind}_versions WHERE retracted = 1";
        return Assert.Single(database.Read(sql, static row => row.GetInt32(0)));
    }

    [Fact]
    public async Task AShorterPdfRetractsThePagesItNoLongerHas()
    {
        await using var database = await CreateDatabase();
        await AssertPages(database, Ion, count: 10);

        await database.Record(new Scan(Ion, PageCount: 8));
        await AssertPages(database, Ion, count: 10);
        await RunBoth(database);

        await AssertPages(database, Ion, count: 8);
        await AssertPages(database, "ada.pdf", count: 1);
        Assert.Equal(expected: 2, actual: CountRetractions(database, kind: 1));
    }

    [Fact]
    public async Task OnlyTheRetractionOfAPdfIsSaved()
    {
        await using var database = await CreateDatabase();
        await Retract(database, Ion);

        await AssertPages(database, Ion, count: 0);
        await AssertPages(database, "ada.pdf", count: 1);
        Assert.Equal(expected: 1, actual: CountRetractions(database, kind: 0));
        Assert.Equal(expected: 0, actual: CountRetractions(database, kind: 1));
        Assert.Equal(expected: 0, actual: CountRetractions(database, kind: 2));
    }

    [Fact]
    public async Task APdfThatComesBackNeedsNoJobs()
    {
        await using var database = await CreateDatabase();
        var attemptCount = database.ReadAttempts().Count;
        await Retract(database, Ion);
        await RunBoth(database);

        await database.Record(new Scan(Ion, PageCount: 10));
        await AssertPages(database, Ion, count: 10);
        await RunBoth(database);
        Assert.Equal(expected: attemptCount, actual: database.ReadAttempts().Count);
    }

    [Fact]
    public async Task ARescanThatLeavesOutAPdfOrphansItsJobs()
    {
        await using var database = await CreateDatabase();
        using (var changes = database.Partition.NewChangeSet())
        {
            changes.Rescan([new Scan("ada.pdf", PageCount: 1)]);
            await changes.Save(Ct);
        }
        await AssertPages(database, Ion, count: 0);
        await AssertPages(database, "ada.pdf", count: 1);
    }
}

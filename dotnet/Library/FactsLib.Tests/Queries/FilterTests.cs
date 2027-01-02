namespace FactsLib.Tests;

public sealed class FilterTests
{
    private static readonly PageKey First = new("ion.pdf", 1);
    private static readonly PageKey Second = new("ion.pdf", 2);
    private static readonly PageKey Other = new("ada.pdf", 1);

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task AFilterKeepsTheValuesOfItsVariables()
    {
        await using var database = await CreateDatabase();
        var pages = database.Engine.FindKind<ScanPage>();
        var pdf = "ion.pdf";
        var lowest = 1;
        // The library itself checks the number, since the engine cannot.
#pragma warning disable FL0013
        var filter = pages.Filter(p => p.Key.Pdf == pdf && p.Key.Number > lowest);
#pragma warning restore FL0013
        pdf = "ada.pdf";
        lowest = 0;

        Assert.Equal(expected: [Second], actual: await Find(database, filter));
        Assert.Equal(expected: [Other], actual: await Find(database, pages.Filter(p => p.Key.Pdf == pdf)));
        Assert.Equal(expected: 0, actual: lowest);
    }

    [Fact]
    public async Task FiltersWithAPartForTheLibraryCanOnlyBeJoinedWithAnd()
    {
        await using var database = await CreateDatabase();
        var pages = database.Engine.FindKind<ScanPage>();
        var ofIon = pages.Filter(static p => p.Key.Pdf == "ion.pdf");
#pragma warning disable FL0013
        var ofFirstPages = pages.Filter(static p => p.Key.Number < 2);
        var withText = pages.Filter(static p => p.Text.Length > 1);
#pragma warning restore FL0013

        Assert.Equal(expected: [First], actual: await Find(database, ofIon & ofFirstPages));
        Assert.Equal(expected: [First], actual: await Find(database, ofFirstPages & withText & ofIon));
        Assert.Equal(expected: [First, Second], actual: await Find(database, ofIon & withText));
        Assert.Equal(expected: [Other], actual: await Find(database, !ofIon));

        AssertRefused(() => ofIon | ofFirstPages);
        AssertRefused(() => ofFirstPages | ofIon);
        AssertRefused(() => !ofFirstPages);

        static void AssertRefused(Func<Filter<ScanPage>> join)
        {
            var error = Assert.Throws<ArgumentException>(() => join());
            Assert.Contains(expectedSubstring: "one lambda", actualString: error.Message, StringComparison.Ordinal);
        }
    }

    [Fact]
    public async Task AFilterOfAnotherEngineIsRefused()
    {
        await using var database = await CreateDatabase();
        await using var another = await CreateDatabase();
        var pages = another.Engine.FindKind<ScanPage>();
        var filter = pages.Filter(static p => p.Key.Pdf == "ion.pdf");

        await Assert.ThrowsAsync<ArgumentException>(() => Find(database, filter));
    }

    [Fact]
    public void AFilterOfJobsUsesOnlyTheKeyOfTheAnchor()
    {
        var facts = new FactsBuilder();
        var rules = new ThesisRules(facts);

        _ = rules.Classify.Filter(static c => c.Page.Key.Pdf == "ion.pdf");
        AssertRefused(static c => c.Page.Text == "title");
#pragma warning disable FL0013
        _ = rules.Classify.Filter(static c => c.Page.Key.Number > 1);
        AssertRefused(static c => c.Page.Key.Number > 1 && c.Page.Text.Length > 1);
        AssertRefused(static c => c.Equals(null));
#pragma warning restore FL0013

        void AssertRefused(System.Linq.Expressions.Expression<Func<ClassifyInputs, bool>> condition)
        {
            var error = Assert.Throws<ArgumentException>(() => { _ = rules.Classify.Filter(condition); });
            Assert.StartsWith(
                expectedStartString: "A filter of the jobs of 'classify' can only use the key of 'Page'.",
                actualString: error.Message,
                StringComparison.Ordinal);
        }
    }

    private static async Task<RuleDatabase<ThesisRules>> CreateDatabase()
    {
        var database = await ThesisRules.CreateDatabase();
        using var changes = database.Partition.NewChangeSet();
        changes.AddManualEntryRange<ScanPage>(
        [
            new ScanPage(First, "title"),
            new ScanPage(Second, "body"),
            new ScanPage(Other, "title"),
        ]);
        await changes.Save(Ct);
        return database;
    }

    private static async Task<List<PageKey>> Find(RuleDatabase<ThesisRules> database, Filter<ScanPage> filter)
    {
        await using var found = database.Partition.QueryCurrent(filter, Ct);
        return await found.Select(static page => page.Key.GetValue())
            .ToListAsync(Ct);
    }
}

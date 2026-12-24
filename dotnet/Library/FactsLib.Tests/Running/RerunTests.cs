namespace FactsLib.Tests;

/// <summary>"Running a job again" of chapter 12 of the guide.</summary>
public sealed class RerunTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    /// <summary>Has a scan of three pages, all of them classified.</summary>
    private static async Task<RuleDatabase<ThesisRules>> CreateDatabase()
    {
        var database = await ThesisRules.CreateDatabase();
        await database.Record(new Scan("ion.pdf", PageCount: 3));
        await database.RunBoth();
        return database;
    }

    private static FactKey<ScanPage, PageKey> Page(int number) => ScanPage.NewKey(new PageKey("ion.pdf", number));

    private static int CountAttempts(RuleDatabase<ThesisRules> database, string rule) =>
        database.ReadAttempts().Count(attempt => attempt.Rule == rule);

    [Fact]
    public async Task ARequestedJobRunsOnceMore()
    {
        await using var database = await CreateDatabase();
        var rules = database.Declarations;
        using (var changes = database.Partition.NewChangeSet())
        {
            changes.RequestRerun(rules.Classify, Page(2), note: "bad OCR");
            var counts = await changes.Save(Ct);
            Assert.Equal(expected: Counts.Of(rerunRequests: 1), actual: counts);
        }
        // The old result counts until the job ran.
        Assert.Equal(expected: 3, actual: (await database.ReadCurrent<Classification>()).Count);

        await database.RunBoth();
        Assert.Equal(expected: 4, actual: CountAttempts(database, "classify"));
        await database.RunBoth();
        Assert.Equal(expected: 4, actual: CountAttempts(database, "classify"));
    }

    [Fact]
    public async Task SeveralJobsCanBeRequested()
    {
        await using var database = await CreateDatabase();
        var classify = database.Declarations.Classify;
        using (var changes = database.Partition.NewChangeSet())
        {
            changes.RequestRerunRange(classify, new[] { Page(1) }.Take(1));
            changes.RequestRerunRange(classify, [Page(2), Page(3)]);
            var counts = await changes.Save(Ct);
            Assert.Equal(expected: Counts.Of(rerunRequests: 3), actual: counts);
        }

        await database.RunBoth();

        Assert.Equal(expected: 6, actual: CountAttempts(database, "classify"));
    }

    [Fact]
    public async Task AJobThatIsNamedTwiceIsRequestedOnce()
    {
        await using var database = await CreateDatabase();
        using (var changes = database.Partition.NewChangeSet())
        {
            changes.RequestRerunRange(database.Declarations.Classify, [Page(1), Page(1), Page(2), Page(1)]);
            var counts = await changes.Save(Ct);
            Assert.Equal(expected: Counts.Of(rerunRequests: 2), actual: counts);
        }

        await database.RunBoth();

        Assert.Equal(expected: 5, actual: CountAttempts(database, "classify"));
    }

    [Fact]
    public async Task ARequestForAMissingJobSavesNothing()
    {
        await using var database = await CreateDatabase();
        var classify = database.Declarations.Classify;
        using var changes = database.Partition.NewChangeSet();
        changes.Record(new Scan("ada.pdf", PageCount: 1));
        changes.RequestRerun(classify, Page(4));

        var error = await Assert.ThrowsAsync<JobNotFoundException>(() => changes.Save(Ct));

        Assert.Same(expected: classify, actual: error.Rule);
        Assert.Contains(expectedSubstring: "classify", actualString: error.Message, StringComparison.Ordinal);
        Assert.Single(await database.ReadCurrent<Scan>());
    }

    [Fact]
    public async Task TheOtherChangesComeFirst()
    {
        await using var database = await CreateDatabase();
        var split = database.Declarations.Split;
        using (var changes = database.Partition.NewChangeSet())
        {
            changes.RequestRerun(split, Scan.NewKey("ada.pdf"));
            changes.Record(new Scan("ada.pdf", PageCount: 1));
            var counts = await changes.Save(Ct);
            Assert.Equal(expected: Counts.Of(added: 1, rerunRequests: 1), actual: counts);
        }

        using var retracting = database.Partition.NewChangeSet();
        retracting.RequestRerun(split, Scan.NewKey("ada.pdf"));
        retracting.Retract(Scan.NewKey("ada.pdf"));
        await Assert.ThrowsAsync<JobNotFoundException>(() => retracting.Save(Ct));
        Assert.Equal(expected: 2, actual: (await database.ReadCurrent<Scan>()).Count);
    }

    [Fact]
    public async Task RequestsThatDoNotFitTheRuleAreRefused()
    {
        await using var database = await CreateDatabase();
        await using var other = await ThesisRules.CreateDatabase();
        var classify = database.Declarations.Classify;
        using var changes = database.Partition.NewChangeSet();

        Assert.Throws<ArgumentNullException>(() => changes.RequestRerun(null!));
        Assert.Throws<ArgumentException>(() => changes.RequestRerun(classify));
        Assert.Throws<ArgumentException>(() => changes.RequestRerun(classify, Scan.NewKey("ion.pdf")));
        Assert.Throws<ArgumentException>(() => changes.RequestRerun(other.Declarations.Classify, Page(1)));

        Assert.Equal(expected: Counts.Of(), actual: await changes.Save(Ct));
    }

    [Fact]
    public async Task TheJobOfARuleWithoutAnAnchorIsRequestedWithoutAKey()
    {
        await using var database = await RuleDatabase<Rule>.Create(static facts => NewSummary(facts));
        using (var changes = database.Partition.NewChangeSet())
        {
            changes.RequestRerun(database.Declarations, note: "try again");
            var counts = await changes.Save(Ct);
            Assert.Equal(expected: Counts.Of(rerunRequests: 1), actual: counts);
        }
        var saved = database.Read("SELECT note FROM facts_rerun_requests", static row => row.GetString(0));
        Assert.Equal(expected: ["try again"], actual: saved);
    }

    private static Rule NewSummary(FactsBuilder facts)
    {
        var summary = facts.AddKind("Summary");
        summary.AddProperty<string>("Name", PropertyFlags.Key);
        return facts.Rule()
            .Producing(summary)
            .Create("summary", version: 1);
    }
}

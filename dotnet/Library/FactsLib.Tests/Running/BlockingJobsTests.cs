namespace FactsLib.Tests;

/// <summary>Which unfinished jobs block others, as in chapter 13 of the guide.</summary>
public sealed class BlockingJobsTests
{
    private static readonly BlockingJobs Everything = BlockingJobs.OfCurrentFacts
        | BlockingJobs.CanAddFacts
        | BlockingJobs.Failed
        | BlockingJobs.MissingFact;

    private static readonly JobStates AllStates = JobStates.Stale
        | JobStates.PotentiallyAffected
        | JobStates.UpToDate;

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task ABundleThatIsNotMadeYetBlocksOnlyOnRequest()
    {
        await using var database = await CreateDatabase(packed: "Maria");
        await database.Record(new Author("Ion"));
        await database.Record(new Advisor(Author: "Ion", Name: "Dr. Rusu"));

        await AssertBlocks(database, BlockingJobs.CanAddFacts);
    }

    [Fact]
    public async Task AFailedBundleBlocksOnlyOnRequest()
    {
        await using var database = await CreateDatabase(packed: "Maria");
        await database.Record(new Author("Ion"));
        await database.Record(new Advisor(Author: "Ion", Name: "Dr. Rusu"));
        await database.RunOnce(new ExecuteAllOptions
        {
            Rules = [database.Declarations.PackWith(failing: "Ion")],
            WithoutRules = [database.Declarations.Zip],
        });

        await AssertBlocks(database, BlockingJobs.Failed);
    }

    [Fact]
    public async Task ABundleThatLacksAFactBlocksOnlyOnRequest()
    {
        await using var database = await CreateDatabase(packed: "Maria");
        await database.Record(new Author("Ana"));

        await AssertBlocks(database, BlockingJobs.MissingFact);
    }

    [Fact]
    public async Task AnOldBundleBlocksByDefault()
    {
        await using var database = await CreateDatabase(packed: "Maria");
        await database.Record(new Advisor(Author: "Maria", Name: "Dr. Popa"));

        Assert.Equal(expected: BlockingJobs.OfCurrentFacts, actual: new FrontierOptions().BlockedBy);
        await AssertBlocks(database, BlockingJobs.OfCurrentFacts, BlockingJobs.CanAddFacts);
    }

    [Fact]
    public async Task ExecuteAllLeavesOutWhatIsBlocked()
    {
        await using var database = await CreateDatabase(packed: "Maria");
        await database.Record(new Author("Ana"));
        var rules = database.Declarations;

        await database.RunOnce(new ExecuteAllOptions
        {
            Rules = [rules.PackWith(), rules.RunZip()],
            BlockedBy = BlockingJobs.OfCurrentFacts | BlockingJobs.MissingFact,
        });
        Assert.Empty(await database.ReadCurrent<FinalZip>());

        await database.RunOnce(rules.PackWith(), rules.RunZip());
        var zip = Assert.Single(await database.ReadCurrent<FinalZip>());
        Assert.Equal(expected: "Maria", actual: zip.Authors);
    }

    [Fact]
    public async Task ARunCannotLoosenWhatARuleDeclares()
    {
        await using var database = await CreateDatabase(packed: "Maria", zipBlockedBy: BlockingJobs.MissingFact);
        await database.Record(new Author("Ana"));

        Assert.True(await IsZipBlocked(database, BlockingJobs.None));
        Assert.True(await IsZipBlocked(database, BlockingJobs.CanAddFacts));

        // What the run asks for counts too.
        await database.Record(new Advisor(Author: "Ana", Name: "Dr. Rusu"));
        Assert.False(await IsZipBlocked(database, BlockingJobs.None));
        Assert.True(await IsZipBlocked(database, BlockingJobs.CanAddFacts));
    }

    [Fact]
    public async Task ChangingWhatARuleDeclaresNeedsNoMigration()
    {
        await using var database = await CreateDatabase(packed: "Maria");
        await database.RunOnce(database.Declarations.PackWith(), database.Declarations.RunZip());

        await using var reopened = await database.Reopen(
            static facts => new BundleRules(facts, zipBlockedBy: BlockingJobs.MissingFact),
            TestHandlers.None);

        // The ZIP is finished, so nothing blocks it.
        await reopened.Record(new Author("Ana"));
        await using var jobs = reopened.Partition.QueryJobs(reopened.Declarations.Zip, AllStates, Ct);
        var job = await jobs.SingleAsync(Ct);
        Assert.Equal(expected: JobStates.UpToDate, actual: job.State);
    }

    [Fact]
    public async Task AJobCanWaitWithNoJobAboveIt()
    {
        await using var database = await BundleRules.CreateDatabase(zipBlockedBy: BlockingJobs.MissingFact);
        await database.Record(new Author("Ana"));

        await using var jobs = database.Partition.QueryJobDetails(database.Declarations.Zip, AllStates, Ct);
        var job = await jobs.SingleAsync(Ct);

        Assert.Equal(expected: JobStates.Stale | JobStates.BlockedByJobAbove, actual: job.State);
        Assert.Empty(job.JobsAbove);
        Assert.Empty(job.MissingInputs);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task ALookupOfOneFactCanWaitForMoreToo(bool waits)
    {
        var blockedBy = waits ? BlockingJobs.CanAddFacts : BlockingJobs.None;
        await using var database = await RuleDatabase<CoverRules>.Create(facts => new CoverRules(facts, blockedBy));
        await database.Record(new Author("Ion"));
        await database.RunOnce(new ExecuteAllOptions
        {
            Rules = [database.Declarations.RunZip()],
            WithoutRules = [database.Declarations.Bind],
        });
        await database.Record(new Author("Ana"));

        await using var run = await database.Partition.StartRun(Ct);
        await using var frontier = await run.Frontier(database.Declarations.Bind, Ct);

        // The ZIP of Ana is not made yet, so the cover of Ana is blocked anyway.
        var counts = frontier.RuleProgress.AtStart;
        Assert.Equal(expected: 2, actual: counts.Blocked + counts.ToRun);
        Assert.Equal(expected: waits, actual: counts.Blocked == 2);
    }

    [Fact]
    public void TheyAreJoinedAndNamed()
    {
        var joined = BlockingJobs.OfCurrentFacts | BlockingJobs.CanAddFacts;

        Assert.Equal(expected: joined, actual: joined | BlockingJobs.None | BlockingJobs.CanAddFacts);
        Assert.NotEqual(expected: joined, actual: Everything);
        Assert.Equal(expected: "OfCurrentFacts, CanAddFacts", actual: joined.ToString());
        Assert.Equal(expected: "None", actual: default(BlockingJobs).ToString());
    }

    /// <summary>Has one author with a bundle.</summary>
    private static async Task<RuleDatabase<BundleRules>> CreateDatabase(
        string packed,
        BlockingJobs zipBlockedBy = default)
    {
        var database = await BundleRules.CreateDatabase(zipBlockedBy);
        await database.Record(new Author(packed));
        await database.Record(new Advisor(Author: packed, Name: "Dr. Rusu"));
        await database.RunOnce(new ExecuteAllOptions
        {
            Rules = [database.Declarations.PackWith()],
            WithoutRules = [database.Declarations.Zip],
        });
        return database;
    }

    /// <summary>Checks that the ZIP waits with each of these options, and with no other.</summary>
    private static async Task AssertBlocks(RuleDatabase<BundleRules> database, params BlockingJobs[] blocking)
    {
        BlockingJobs[] all =
        [
            BlockingJobs.OfCurrentFacts,
            BlockingJobs.CanAddFacts,
            BlockingJobs.Failed,
            BlockingJobs.MissingFact,
        ];
        foreach (var jobs in all)
        {
            bool isBlocked = await IsZipBlocked(database, jobs);
            Assert.Equal(expected: blocking.Contains(jobs), actual: isBlocked);
        }
        Assert.False(await IsZipBlocked(database, BlockingJobs.None));
        Assert.True(await IsZipBlocked(database, Everything));
    }

    private static async Task<bool> IsZipBlocked(RuleDatabase<BundleRules> database, BlockingJobs blockedBy)
    {
        await using var run = await database.Partition.StartRun(Ct);
        var options = new FrontierOptions
        {
            BlockedBy = blockedBy,
        };
        await using var frontier = await run.Frontier(database.Declarations.Zip, options, Ct);
        var counts = frontier.RuleProgress.AtStart;
        Assert.Equal(expected: 1, actual: counts.Blocked + counts.ToRun);
        return counts.Blocked == 1;
    }
}

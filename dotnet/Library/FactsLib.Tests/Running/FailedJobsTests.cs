namespace FactsLib.Tests;

/// <summary>Which failed jobs a run tries again.</summary>
public sealed class FailedJobsTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task FailedJobsRunAgainAsTheHostSays()
    {
        await using var database = await CreateDatabase();

        Assert.Equal(expected: 1, actual: await CountFailures(database, default));
        Assert.Equal(expected: 1, actual: await CountFailures(database, FailedJobs.ExcludeFailedInRun));
        Assert.Equal(expected: 0, actual: await CountFailures(database, FailedJobs.ExcludeAllFailed));
        // Once in each pass.
        Assert.Equal(expected: 2, actual: await CountFailures(database, FailedJobs.Include));

        // The failure was for the old version.
        await database.Record(new Advisor(Author: "Ion", Name: "Dr. Popa"));
        Assert.Equal(expected: 1, actual: await CountFailures(database, FailedJobs.ExcludeAllFailed));
    }

    [Fact]
    public async Task WhatIsLeftOutIsCounted()
    {
        await using var database = await CreateDatabase();
        await CountFailures(database, default);

        await using var run = await database.Partition.StartRun(Ct);
        var options = new FrontierOptions
        {
            FailedJobs = FailedJobs.ExcludeAllFailed,
        };
        await using var frontier = await run.Frontier(database.Declarations.Pack, options, Ct);

        Assert.Equal(expected: 1, actual: frontier.RuleProgress.AtStart.FailedBefore);
        Assert.Null(await frontier.Claim(maxJobs: 1, Ct));
    }

    private static async Task<RuleDatabase<BundleRules>> CreateDatabase()
    {
        var database = await BundleRules.CreateDatabase();
        await database.Record(new Author("Ion"));
        await database.Record(new Advisor(Author: "Ion", Name: "Dr. Rusu"));
        return database;
    }

    /// <summary>Goes twice through the rule in one run, and returns how often its job failed.</summary>
    private static async Task<int> CountFailures(RuleDatabase<BundleRules> database, FailedJobs failedJobs)
    {
        var before = database.ReadAttempts().Count;
        var options = new ExecuteAllOptions
        {
            Rules = [database.Declarations.PackWith(failing: "Ion")],
            WithoutRules = [database.Declarations.Zip],
            FailedJobs = failedJobs,
        };
        await using var run = await database.Partition.StartRun(Ct);
        await run.ExecuteAll(options, Ct);
        await run.ExecuteAll(options, Ct);
        await run.Finish(Ct);
        return database.ReadAttempts().Count - before;
    }
}

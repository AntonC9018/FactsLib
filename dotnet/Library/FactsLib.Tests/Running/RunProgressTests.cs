namespace FactsLib.Tests;

/// <summary>What a run says about how far it is, as in chapter 13 of the guide.</summary>
public sealed class RunProgressTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private sealed class Reports(Action<RunProgress>? check = null) : List<RunProgress>, IProgress<RunProgress>
    {
        public void Report(RunProgress value)
        {
            Add(value);
            check?.Invoke(value);
        }
    }

    private static async Task<RuleDatabase<ThesisRules>> CreateDatabase()
    {
        var database = await ThesisRules.CreateDatabase();
        Scan[] scans =
        [
            new("ana.pdf", PageCount: 2),
            new("ion.pdf", PageCount: 3),
        ];
        await database.Record(scans);
        return database;
    }

    private static ExecuteAllOptions NewOptions(ThesisRules rules, IProgress<RunProgress> progress)
    {
        return new ExecuteAllOptions
        {
            Rules =
            [
                rules.Split.RunWith(ThesisJobs.Split, chunkSize: 1),
                rules.Classify.RunWith(ThesisJobs.Classify, chunkSize: 3),
            ],
            Progress = progress,
        };
    }

    [Fact]
    public async Task EachRuleAndChunkIsReported()
    {
        await using var database = await CreateDatabase();
        var reports = new Reports();

        await database.RunOnce(NewOptions(database.Declarations, reports));

        var texts = reports.Select(static report =>
        {
            var (run, rule) = (report.Run, report.Rule);
            var chunk = report.Chunk is { } it ? $", chunk {it.Number} of {it.JobCount}, {it.ChunksLeft} left" : "";
            return $"{report.Step} {run.RuleNumber}/{run.RuleCount} {rule.Rule.Name}: "
                + $"{rule.SoFar.Accepted} of {rule.AtStart.ToRun}, in all {run.SoFar.Accepted} of {run.AtStart.ToRun}"
                + chunk;
        });
        Assert.Equal(
            expected:
            [
                "RuleStarted 1/2 split: 0 of 2, in all 0 of 2",
                "ChunkStarted 1/2 split: 0 of 2, in all 0 of 2, chunk 1 of 1, 1 left",
                "ChunkFinished 1/2 split: 1 of 2, in all 1 of 2, chunk 1 of 1, 1 left",
                "ChunkStarted 1/2 split: 1 of 2, in all 1 of 2, chunk 2 of 1, 0 left",
                "ChunkFinished 1/2 split: 2 of 2, in all 2 of 2, chunk 2 of 1, 0 left",
                "RuleFinished 1/2 split: 2 of 2, in all 2 of 2",
                "RuleStarted 2/2 classify: 0 of 5, in all 2 of 7",
                "ChunkStarted 2/2 classify: 0 of 5, in all 2 of 7, chunk 1 of 3, 1 left",
                "ChunkFinished 2/2 classify: 3 of 5, in all 5 of 7, chunk 1 of 3, 1 left",
                "ChunkStarted 2/2 classify: 3 of 5, in all 5 of 7, chunk 2 of 2, 0 left",
                "ChunkFinished 2/2 classify: 5 of 5, in all 7 of 7, chunk 2 of 2, 0 left",
                "RuleFinished 2/2 classify: 5 of 5, in all 7 of 7",
            ],
            actual: texts);
        Assert.Equal(expected: "RuleFinished: classify, rule 2 of 2", actual: reports[^1].ToString());
    }

    [Fact]
    public async Task ARuleWithoutJobsIsReportedToo()
    {
        await using var database = await CreateDatabase();
        await database.RunOnce(NewOptions(database.Declarations, new Reports()));
        var reports = new Reports();

        await database.RunOnce(NewOptions(database.Declarations, reports));

        Assert.Equal(
            expected:
            [
                ProgressStep.RuleStarted,
                ProgressStep.RuleFinished,
                ProgressStep.RuleStarted,
                ProgressStep.RuleFinished,
            ],
            actual: reports.Select(static report => report.Step));
        Assert.Equal(expected: 7, actual: reports[^1].Run.AtStart.UpToDate);
        Assert.Equal(expected: 0, actual: reports[^1].Run.AtStart.ToRun);
    }

    [Fact]
    public async Task AHandlerThatThrowsEndsThePass()
    {
        await using var database = await CreateDatabase();
        var reports = new Reports(static report =>
        {
            if (report.Step == ProgressStep.ChunkStarted)
            {
                throw new TimeoutException("The window was closed.");
            }
        });
        var options = NewOptions(database.Declarations, reports);

        await Assert.ThrowsAsync<TimeoutException>(() => database.RunOnce(options));

        Assert.Equal(expected: 2, actual: reports.Count);
        var attempt = Assert.Single(database.ReadAttempts());
        Assert.Equal(expected: SavedEnding.Cancelled, actual: attempt.Ending);
        // The next run does the rest.
        await database.RunOnce(NewOptions(database.Declarations, new Reports()));
        var pages = await database.ReadCurrent<ScanPage>();
        Assert.Equal(expected: 5, actual: pages.Count);
    }

    [Fact]
    public async Task NothingIsReportedAfterAFunctionThrew()
    {
        await using var database = await CreateDatabase();
        var rules = database.Declarations;
        var reports = new Reports();
        var options = new ExecuteAllOptions
        {
            Rules =
            [
                rules.Split.RunWith(static (_, _) => throw new TimeoutException("The service is down."), chunkSize: 1),
            ],
            WithoutRules = [rules.Classify],
            Progress = reports,
        };

        await Assert.ThrowsAsync<TimeoutException>(() => database.RunOnce(options));

        Assert.Equal(
            expected: [ProgressStep.RuleStarted, ProgressStep.ChunkStarted],
            actual: reports.Select(static report => report.Step));
        Assert.Equal(expected: 1, actual: reports[0].Run.RuleCount);
    }

    [Fact]
    public async Task ALoopOfItsOwnReadsTheSameNumbers()
    {
        await using var database = await CreateDatabase();
        await using var run = await database.Partition.StartRun(Ct);
        await using var frontier = await run.Frontier(database.Declarations.Split, Ct);
        Assert.Same(expected: database.Declarations.Split, actual: frontier.RuleProgress.Rule);
        Assert.Equal(expected: 2, actual: frontier.RuleProgress.AtStart.ToRun);
        Assert.Null(frontier.ChunkProgress);

        await using (var chunk = await frontier.Claim(maxJobs: 1, Ct))
        {
            Assert.NotNull(chunk);
            await ThesisJobs.Split(chunk, Ct);
            Assert.Equal(expected: 0, actual: frontier.RuleProgress.SoFar.Accepted);
            await chunk.Finish(Ct);
            Assert.Equal(expected: 1, actual: frontier.RuleProgress.SoFar.Accepted);
        }
        Assert.Equal(expected: 1, actual: frontier.RuleProgress.SoFar.Accepted);

        // Disposing a chunk saves what its jobs reported too.
        await using (var chunk = await frontier.Claim(maxJobs: 1, Ct))
        {
            Assert.NotNull(chunk);
            Assert.Equal(expected: 2, actual: frontier.ChunkProgress?.Number);
            chunk.Jobs[0].Fail("The scan is unreadable.");
        }
        Assert.Equal(expected: 1, actual: frontier.RuleProgress.SoFar.Accepted);
        Assert.Equal(expected: 1, actual: frontier.RuleProgress.SoFar.Failed);
    }
}

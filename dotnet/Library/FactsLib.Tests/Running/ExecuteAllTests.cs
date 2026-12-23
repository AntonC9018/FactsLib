namespace FactsLib.Tests;

/// <summary>Chapter 4 of the guide.</summary>
public sealed class ExecuteAllTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private static readonly PageKey Ion1 = new("ion.pdf", 1);
    private static readonly PageKey Ion2 = new("ion.pdf", 2);
    private static readonly PageKey Ion3 = new("ion.pdf", 3);

    [Fact]
    public async Task RunsTheRulesInTheOrderTheyDependOnEachOther()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var rules = database.Declarations;
        await database.Record(new Scan("ion.pdf", PageCount: 3));
        await database.Record(new Scan("ada.pdf", PageCount: 1));

        await database.RunOnce(
            rules.Classify.RunWith(ThesisJobs.Classify, chunkSize: 2),
            rules.Split.RunWith(ThesisJobs.Split, chunkSize: 1));

        var classifications = await database.ReadCurrent<Classification>();
        Assert.Equal(
            expected:
            [
                new Classification(new PageKey("ada.pdf", 1), DocType.Title, Name: null, Count: null),
                new Classification(Ion1, DocType.Title, Name: null, Count: null),
                new Classification(Ion2, DocType.Other, Name: null, Count: null),
                new Classification(Ion3, DocType.Other, Name: null, Count: null),
            ],
            actual: classifications.OrderBy(static c => c.Page.Pdf, StringComparer.Ordinal)
                .ThenBy(static c => c.Page.Number));
        var attempts = database.ReadAttempts();
        Assert.Equal(expected: 6, actual: attempts.Count);
        Assert.All(attempts, static attempt => Assert.Equal(SavedEnding.Accepted, attempt.Ending));
        var runEnding = Assert.Single(database.ReadRuns());
        Assert.Equal(expected: SavedRunEnding.Finished, actual: runEnding);
    }

    [Fact]
    public async Task CallsNoFunctionIfNothingChanged()
    {
        await using var database = await ThesisRules.CreateDatabase();
        await database.Record(new Scan("ion.pdf", PageCount: 3));
        await RunBoth(database);

        var rules = database.Declarations;
        await database.RunOnce(
            rules.Split.RunWith(static (_, _) => throw new InvalidOperationException("Split ran."), chunkSize: 1),
            rules.Classify.RunWith(static (_, _) => throw new InvalidOperationException("Classify ran."), chunkSize: 1));
    }

    [Fact]
    public async Task RunsOnlyTheJobsOfChangedFactsAgain()
    {
        await using var database = await ThesisRules.CreateDatabase();
        await database.Record(new Scan("ion.pdf", PageCount: 1));
        await database.Record(new Scan("ada.pdf", PageCount: 1));
        await RunBoth(database);

        await database.Record(new Scan("ion.pdf", PageCount: 2));
        var ran = await RunBoth(database);

        // The first page of ion.pdf was output again with the same values, so it is not a new version.
        Assert.Equal(expected: ["ion.pdf"], actual: ran.Split);
        Assert.Equal(expected: [Ion2], actual: ran.Classified);
    }

    [Fact]
    public async Task ANewVersionOfTheCodeRunsAllJobsAgain()
    {
        await using var database = await ThesisRules.CreateDatabase();
        await database.Record(new Scan("ion.pdf", PageCount: 2));
        await RunBoth(database);

        await using var reopened = await database.Reopen(static facts => new ThesisRules(facts, classifyVersion: 2));
        var ran = await RunBoth(reopened);

        Assert.Empty(ran.Split);
        Assert.Equal(expected: [Ion1, Ion2], actual: ran.Classified);
    }

    [Fact]
    public async Task TriesAFailedJobOnceInEachRun()
    {
        await using var database = await ThesisRules.CreateDatabase();
        await database.Record(new Scan("ion.pdf", PageCount: 3));
        var rules = database.Declarations;
        var tried = new List<PageKey>();
        var classify = rules.Classify.RunWith(
            (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    var key = job.Inputs.Page.Key.GetValue();
                    tried.Add(key);
                    if (key == Ion2)
                    {
                        job.Fail(new InvalidDataException("The page is unreadable."));
                    }
                    else
                    {
                        job.Complete(ThesisJobs.ClassificationOf(job));
                    }
                }
                return Task.CompletedTask;
            },
            chunkSize: 1);

        var split = rules.Split.RunWith(ThesisJobs.Split, chunkSize: 1);
        await database.RunOnce(split, classify);
        await database.RunOnce(split, classify);

        Assert.Equal(expected: [Ion1, Ion2, Ion3, Ion2], actual: tried);
        var failures = database.ReadAttempts()
            .FindAll(static attempt => attempt.Ending == SavedEnding.Failed);
        Assert.Equal(expected: 2, actual: failures.Count);
        Assert.All(
            failures,
            static failure =>
            {
                Assert.Equal(SavedFailure.Host, failure.Failure);
                Assert.Equal("The page is unreadable.", failure.Message);
                Assert.StartsWith("System.IO.InvalidDataException: The page is unreadable.", failure.Details, StringComparison.Ordinal);
            });
        Assert.Equal(expected: 2, actual: (await database.ReadCurrent<Classification>()).Count);
    }

    [Fact]
    public async Task AJobWithoutAResultFails()
    {
        await using var database = await ThesisRules.CreateDatabase();
        await database.Record(new Scan("ion.pdf", PageCount: 1));
        var rules = database.Declarations;

        await database.RunOnce(
            rules.Split.RunWith(static (_, _) => Task.CompletedTask, chunkSize: 1),
            rules.Classify.RunWith(ThesisJobs.Classify, chunkSize: 1));

        var attempt = Assert.Single(database.ReadAttempts());
        Assert.Equal(SavedEnding.Failed, attempt.Ending);
        Assert.Equal(SavedFailure.NoResult, attempt.Failure);
    }

    [Fact]
    public async Task AnExceptionStopsThePassAndKeepsTheResultsSoFar()
    {
        await using var database = await ThesisRules.CreateDatabase();
        await database.Record(new Scan("ion.pdf", PageCount: 3));
        var rules = database.Declarations;
        var error = new TimeoutException("The service is down.");

        var split = rules.Split.RunWith(ThesisJobs.Split, chunkSize: 1);
        var classify = rules.Classify.RunWith(
            (chunk, _) =>
            {
                var first = chunk.Jobs[0];
                first.Complete(ThesisJobs.ClassificationOf(first));
                chunk.Jobs[1].Fail("The page is unreadable.");
                throw error;
            },
            chunkSize: 10);

        var thrown = await Assert.ThrowsAsync<TimeoutException>(() => database.RunOnce(split, classify));

        Assert.Same(expected: error, actual: thrown);
        var endings = database.ReadAttempts()
            .ConvertAll(static attempt => attempt.Ending);
        Assert.Equal(
            expected: [SavedEnding.Accepted, SavedEnding.Accepted, SavedEnding.Failed, SavedEnding.Cancelled],
            actual: endings);
        var runEnding = Assert.Single(database.ReadRuns());
        Assert.Equal(expected: SavedRunEnding.Cancelled, actual: runEnding);
        var saved = Assert.Single(await database.ReadCurrent<Classification>());
        Assert.Equal(expected: Ion1, actual: saved.Page);

        var ran = await RunBoth(database);
        Assert.Equal(expected: [Ion2, Ion3], actual: ran.Classified);
    }

    [Fact]
    public async Task CancellingStopsThePass()
    {
        await using var database = await ThesisRules.CreateDatabase();
        await database.Record(new Scan("ion.pdf", PageCount: 1));
        var rules = database.Declarations;
        using var cancel = CancellationTokenSource.CreateLinkedTokenSource(Ct);

        await using (var run = await database.Partition.StartRun(Ct))
        {
            var options = new ExecuteAllOptions
            {
                Rules =
                [
                    rules.Split.RunWith(
                        async (_, ct) =>
                        {
                            await cancel.CancelAsync();
                            ct.ThrowIfCancellationRequested();
                        },
                        chunkSize: 1),
                ],
                WithoutRules = [rules.Classify],
            };
            await Assert.ThrowsAnyAsync<OperationCanceledException>(() => run.ExecuteAll(options, cancel.Token));
        }

        var attempt = Assert.Single(database.ReadAttempts());
        Assert.Equal(SavedEnding.Cancelled, attempt.Ending);
    }

    [Fact]
    public async Task EveryRuleMustBeListedOnce()
    {
        await using var database = await ThesisRules.CreateDatabase();
        await database.Record(new Scan("ion.pdf", PageCount: 1));
        var rules = database.Declarations;
        var split = rules.Split.RunWith(ThesisJobs.Split, chunkSize: 1);
        await using var run = await database.Partition.StartRun(Ct);

        var missing = await Assert.ThrowsAsync<ArgumentException>(() => ExecuteAll([split], without: []));
        Assert.StartsWith(
            "Rule 'classify' has no function. Add it to `Rules`, or to `WithoutRules` to leave it out.",
            missing.Message,
            StringComparison.Ordinal);
        var twice = await Assert.ThrowsAsync<ArgumentException>(() => ExecuteAll([split], [rules.Classify, rules.Split]));
        Assert.StartsWith("Rule 'split' is listed twice.", twice.Message, StringComparison.Ordinal);
        var others = new ThesisRules(new FactsBuilder());
        await Assert.ThrowsAsync<ArgumentException>(() => ExecuteAll([split], [others.Classify]));
        Assert.Empty(database.ReadAttempts());

        await ExecuteAll([split], [rules.Classify]);
        Assert.Single(await database.ReadCurrent<ScanPage>());
        Assert.Empty(await database.ReadCurrent<Classification>());

        Task ExecuteAll(RuleCode[] listed, IRule[] without)
        {
            var options = new ExecuteAllOptions
            {
                Rules = listed,
                WithoutRules = without,
            };
            return run.ExecuteAll(options, Ct);
        }
    }

    [Fact]
    public async Task TheLogScopeNamesTheRunTheAttemptAndTheRule()
    {
        await using var database = await ThesisRules.CreateDatabase();
        await database.Record(new Scan("ion.pdf", PageCount: 1));
        var rules = database.Declarations;
        Attempt? attempt = null;

        await database.RunOnce(
            rules.Split.RunWith(
                (chunk, _) =>
                {
                    attempt = Assert.Single(chunk.Jobs).Attempt;
                    return Task.CompletedTask;
                },
                chunkSize: 1),
            rules.Classify.RunWith(ThesisJobs.Classify, chunkSize: 1));

        var saved = Assert.Single(database.ReadAttempts());
        Assert.NotNull(attempt);
        Assert.Equal(expected: saved.Id, actual: attempt.Id.Value);
        Assert.Equal(
            expected:
            [
                new KeyValuePair<string, object>("RunId", saved.Run),
                new KeyValuePair<string, object>("AttemptId", saved.Id),
                new KeyValuePair<string, object>("Rule", "split"),
            ],
            actual: attempt.LogScope);
        Assert.Equal(
            expected: $"RunId:{saved.Run} AttemptId:{saved.Id} Rule:split",
            actual: attempt.LogScope.ToString());
    }

    private sealed record RanJobs(string[] Split, PageKey[] Classified);

    /// <summary>Runs both rules and returns the jobs that ran, sorted.</summary>
    private static async Task<RanJobs> RunBoth(RuleDatabase<ThesisRules> database)
    {
        var rules = database.Declarations;
        var split = new List<string>();
        var classified = new List<PageKey>();
        await database.RunOnce(
            rules.Split.RunWith(
                (chunk, ct) =>
                {
                    split.AddRange(chunk.Jobs.Select(static job => job.Inputs.Pdf.Path.GetValue()));
                    return ThesisJobs.Split(chunk, ct);
                },
                chunkSize: 2),
            rules.Classify.RunWith(
                (chunk, ct) =>
                {
                    classified.AddRange(chunk.Jobs.Select(static job => job.Inputs.Page.Key.GetValue()));
                    return ThesisJobs.Classify(chunk, ct);
                },
                chunkSize: 2));
        split.Sort(StringComparer.Ordinal);
        var sortedPages = classified
            .OrderBy(static key => key.Pdf, StringComparer.Ordinal)
            .ThenBy(static key => key.Number);
        return new RanJobs([.. split], [.. sortedPages]);
    }
}

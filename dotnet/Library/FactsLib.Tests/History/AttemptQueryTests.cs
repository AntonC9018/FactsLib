namespace FactsLib.Tests;

/// <summary>Querying attempts and runs, as in chapter 11 of the guide.</summary>
public sealed class AttemptQueryTests
{
    private const string Ion = PageOwnerRules.Ion;

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task AJobHasAHistory()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        var (rules, year) = (database.Declarations, database.Partition);
        await database.Record(new Scan(Ion, PageCount: 2));
        var start = DateTimeOffset.UtcNow;
        await database.RunAll(failing: 2);
        await database.RunAll();

        var secondPage = rules.Classify.Filter(
            static inputs => inputs.Page.Key.Pdf == Ion && inputs.Page.Key.Number == 2);
        await using var attempts = year.QueryAttempts(rules.Classify, secondPage, Ct);
        var found = await attempts.ToListAsync(Ct);

        Assert.Equal(
            expected: ["classify(ion.pdf, 2): Accepted", "classify(ion.pdf, 2): Failed"],
            actual: found.Select(static attempt => attempt.ToString()));
        var failed = found[1];
        Assert.Equal(expected: "OCR crashed", actual: failed.Error);
        Assert.Equal(expected: AttemptEnding.Failed, actual: failed.Ending);
        Assert.Equal(expected: new ImplementationVersion(1), actual: failed.Version);
        Assert.Equal(expected: 2, actual: failed.Inputs.Page.Key.Number);
        var latest = start.AddMinutes(5);
        Assert.InRange(failed.StartedAt, low: start, high: latest);
        Assert.InRange(failed.EndedAt!.Value, low: failed.StartedAt, high: found[0].StartedAt);
        Assert.Null(found[0].Error);
        Assert.NotEqual(expected: failed.Run, actual: found[0].Run);

        await using var ofRun = year.QueryAttempts(failed.Run, Ct);
        Assert.Equal(
            expected: ["classify(ion.pdf, 2)", "classify(ion.pdf, 1)", "split(ion.pdf)"],
            actual: await ofRun
                .Select(static attempt => attempt.Job.ToString())
                .ToListAsync(Ct));
        await using var ofNoRun = year.QueryAttempts(new RunId(12345), Ct);
        Assert.Empty(await ofNoRun.ToListAsync(Ct));
    }

    [Fact]
    public async Task DetailsTellWhyEachAttemptRan()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        var (rules, year) = (database.Declarations, database.Partition);
        await database.Record(new Scan(Ion, PageCount: 1));
        await database.RunAll();
        await database.EnterName(page: 1, "Ion");
        await database.RunAll();
        using (var changes = year.NewChangeSet())
        {
            changes.RequestRerun(rules.Attribute, Scan.NewKey(Ion));
            await changes.Save(Ct);
        }
        await database.RunAll();

        await using var attempts = year.QueryAttemptDetails(rules.Attribute, Ct);
        var found = await attempts.ToListAsync(Ct);

        Assert.Equal(expected: 3, actual: found.Count);
        Assert.True(found[0].Reasons.RerunRequested);
        Assert.False(found[0].Reasons.InputsChanged);
        Assert.Empty(found[0].Changes);
        Assert.True(found[1].Reasons.InputsChanged);
        var change = Assert.Single(found[1].Changes);
        Assert.NotNull(change.After);
        var entered = change.After.Value.As<Classification>();
        Assert.Equal(expected: "Ion", actual: entered.Name?.GetValue());
        Assert.True(found[2].Reasons.NeverRan);
        Assert.Empty(found[2].Changes);

        await using var ofRun = year.QueryAttemptDetails(found[1].Run, Ct);
        var untyped = await ofRun.SingleAsync(Ct);
        Assert.Equal(expected: found[1].Id, actual: untyped.Id);
        Assert.True(untyped.Reasons.InputsChanged);
    }

    [Fact]
    public async Task ANewVersionOfARuleIsAReason()
    {
        await using var first = await PageOwnerRules.CreateDatabase();
        await first.Record(new Scan(Ion, PageCount: 1));
        await first.RunAll();
        await using var database = await first.Reopen(PageOwnerRules.DeclareWithNewClassify);
        var (rules, year) = (database.Declarations, database.Partition);

        await using (var jobs = year.QueryJobs(rules.Classify, JobStates.Stale, Ct))
        {
            var job = await jobs.SingleAsync(Ct);
            Assert.True(job.Reasons.ImplementationVersionChanged);
        }
        await database.RunAll();

        await using var attempts = year.QueryAttemptDetails(rules.Classify, Ct);
        var versions = await attempts
            .Select(static attempt => $"{attempt.Version.Value} {attempt.Reasons}")
            .ToListAsync(Ct);
        Assert.Equal(expected: ["2 ImplementationVersionChanged", "1 NeverRan"], actual: versions);
    }

    [Fact]
    public async Task RunsAreListedFromTheNewest()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        var year = database.Partition;
        await database.Record(new Scan(Ion, PageCount: 1));
        await database.RunAll();
        var cancelled = await year.StartRun(Ct);
        await cancelled.DisposeAsync();
        await using var open = await year.StartRun(Ct);
        await using var frontier = await open.Frontier(database.Declarations.Split, Ct);

        await using var runs = year.QueryRuns(Ct);
        var found = await runs.ToListAsync(Ct);
        await runs.DisposeAsync();

        Assert.Equal(
            expected: [null, RunEnding.Cancelled, RunEnding.Finished],
            actual: found.Select(static run => run.Ending));
        Assert.Equal(expected: open.Id, actual: found[0].Id);
        Assert.Null(found[0].EndedAt);
        Assert.InRange(found[2].EndedAt!.Value, low: found[2].StartedAt, high: found[1].StartedAt);
    }

    [Fact]
    public async Task ARunningAttemptHasNoEnding()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        var (rules, year) = (database.Declarations, database.Partition);
        await database.Record(new Scan(Ion, PageCount: 1));
        await using var run = await year.StartRun(Ct);
        await using var frontier = await run.Frontier(rules.Split, Ct);
        await using var chunk = await frontier.Claim(maxJobs: 1, Ct);
        Assert.NotNull(chunk);

        await using var attempts = year.QueryAttempts(run.Id, Ct);
        var attempt = await attempts.SingleAsync(Ct);

        Assert.Equal(expected: chunk.Jobs[0].Attempt.Id, actual: attempt.Id);
        Assert.Null(attempt.Ending);
        Assert.Null(attempt.EndedAt);
        Assert.Equal(expected: "split(ion.pdf): Running", actual: attempt.ToString());
    }
}

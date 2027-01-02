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

        var ofIon = rules.Attribute.Filter(static inputs => inputs.Pdf.Path == Ion);
        await using var filtered = year.QueryAttemptDetails(rules.Attribute, ofIon, Ct);
        Assert.Equal(
            expected: found.Select(static attempt => attempt.Id),
            actual: await filtered
                .Select(static attempt => attempt.Id)
                .ToListAsync(Ct));
        var ofAna = rules.Attribute.Filter(static inputs => inputs.Pdf.Path == "ana.pdf");
        await using var ofOther = year.QueryAttemptDetails(rules.Attribute, ofAna, Ct);
        Assert.Empty(await ofOther.ToListAsync(Ct));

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
        var lastTwo = await runs
            .Take(2)
            .Select(static run => run.Id)
            .ToListAsync(Ct);
        await runs.DisposeAsync();

        Assert.Equal(
            expected: [null, RunEnding.Cancelled, RunEnding.Finished],
            actual: found.Select(static run => run.Ending));
        Assert.Equal(expected: open.Id, actual: found[0].Id);
        Assert.Equal(expected: [found[0].Id, found[1].Id], actual: lastTwo);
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

    [Fact]
    public async Task AnAttemptWithoutASavedResultTellsHowItEnded()
    {
        await using var first = await PageOwnerRules.CreateDatabase();
        await first.Record(new Scan(Ion, PageCount: 1));
        string copy;
        await using (var run = await first.Partition.StartRun(Ct))
        {
            await using var frontier = await run.Frontier(first.Declarations.Split, Ct);
            await using (var outdated = await frontier.Claim(maxJobs: 1, Ct))
            {
                Assert.NotNull(outdated);
                await first.Record(new Scan(Ion, PageCount: 2));
                await ThesisJobs.Split(outdated, Ct);
                await outdated.Finish(Ct);
            }
            await using var nextFrontier = await run.Frontier(first.Declarations.Split, Ct);
            await using (var unfinished = await nextFrontier.Claim(maxJobs: 1, Ct))
            {
                Assert.NotNull(unfinished);
            }
        }
        await using (var run = await first.Partition.StartRun(Ct))
        {
            await using var frontier = await run.Frontier(first.Declarations.Split, Ct);
            await using var chunk = await frontier.Claim(maxJobs: 1, Ct);
            Assert.NotNull(chunk);
            copy = first.CopyAsAfterCrash();
        }
        await using var database = await first.OpenCopy(copy, PageOwnerRules.Declare);
        var year = database.Partition;
        await using var next = await year.StartRun(Ct);

        await using var attempts = year.QueryAttempts(database.Declarations.Split, Ct);
        Assert.Equal(
            expected: [AttemptEnding.Interrupted, AttemptEnding.Cancelled, AttemptEnding.Rejected],
            actual: await attempts
                .Select(static attempt => attempt.Ending)
                .ToListAsync(Ct));
        await using var runs = year.QueryRuns(Ct);
        Assert.Equal(
            expected: [null, RunEnding.Interrupted, RunEnding.Cancelled],
            actual: await runs
                .Select(static run => run.Ending)
                .ToListAsync(Ct));
    }

    [Fact]
    public async Task TheAttemptsOfAJobStayAfterItIsGone()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        var (rules, year) = (database.Declarations, database.Partition);
        await database.Record(new Scan(Ion, PageCount: 1));
        await database.RunAll();
        using (var changes = year.NewChangeSet())
        {
            changes.Retract(Scan.NewKey(Ion));
            await changes.Save(Ct);
        }
        await using var jobs = year.QueryJobs(rules.Split, JobQueries.AllStates, Ct);
        Assert.Empty(await jobs.ToListAsync(Ct));

        var ofIon = rules.Split.Filter(static inputs => inputs.Pdf.Path == Ion);
        await using var attempts = year.QueryAttemptDetails(rules.Split, ofIon, Ct);
        var attempt = await attempts.SingleAsync(Ct);

        Assert.Equal(expected: Ion, actual: attempt.Inputs.Pdf.Path.GetValue());
        Assert.Equal(expected: AttemptEnding.Accepted, actual: attempt.Ending);
        Assert.True(attempt.Reasons.NeverRan);
    }
}

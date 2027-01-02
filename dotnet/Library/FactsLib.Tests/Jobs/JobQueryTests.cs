using static FactsLib.Tests.JobQueries;

namespace FactsLib.Tests;

/// <summary>Querying jobs, as in chapter 11 of the guide.</summary>
public sealed class JobQueryTests
{
    private const string Ion = PageOwnerRules.Ion;

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private static TFact Read<TFact>(Accessor? fact) where TFact : notnull
    {
        Assert.NotNull(fact);
        return fact.Value.As<TFact>()
            .GetValue();
    }

    [Fact]
    public async Task EachJobIsListedWithItsState()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        var (rules, year) = (database.Declarations, database.Partition);
        await database.Record(new Scan(Ion, PageCount: 2));

        var before = await Print(year.QueryJobs(AllStates, Ct));
        Assert.Equal(expected: ["split(ion.pdf): Stale", "attribute(ion.pdf): Stale, BlockedByMissingFact"], actual: before);

        await database.RunAll(failing: 2);
        var after = await Print(year.QueryJobs(AllStates, Ct));
        Assert.Equal(
            expected:
            [
                "split(ion.pdf): UpToDate",
                "classify(ion.pdf, 1): UpToDate",
                "classify(ion.pdf, 2): Stale, Failed",
                "attribute(ion.pdf): Stale, BlockedByMissingFact",
            ],
            actual: after);

        await using var jobs = year.QueryJobs(rules.Classify, JobStates.Failed | JobStates.Blocked, Ct);
        var job = await jobs.SingleAsync(Ct);
        Assert.Equal(expected: 2, actual: job.Inputs.Page.Key.Number);
        Assert.True(job.State.IsFailed);
        Assert.True(job.State.IsStale);
        Assert.False(job.State.IsBlocked);
        Assert.False(job.State.IsUpToDate);
        Assert.True(job.Reasons.LatestAttemptNotAccepted);
        Assert.False(job.Reasons.NeverRan);
        Assert.Equal(expected: "OCR crashed", actual: job.Error);
        Assert.Same(expected: rules.Classify, actual: job.Job.Rule);

        // The text is not part of the key.
        Assert.Throws<InvalidOperationException>(() => job.Inputs.Page.Text.GetValue());
    }

    [Fact]
    public async Task OnlyTheAnchorOfAJobIsKnown()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        await database.Record(new Scan(Ion, PageCount: 1));
        await using var jobs = database.Partition.QueryJobs(database.Declarations.Attribute, AllStates, Ct);

        var job = await jobs.SingleAsync(Ct);

        Assert.Equal(expected: Ion, actual: job.Inputs.Pdf.Path.GetValue());
        var exception = Assert.Throws<InvalidOperationException>(() => job.Inputs.Pages);
        Assert.Contains("'Pages'", exception.Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task DetailsTellWhatIsMissingAndWhatRunsFirst()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        var (rules, year) = (database.Declarations, database.Partition);
        await database.Record(new Scan(Ion, PageCount: 3));
        await database.RunAll(failing: 2);

        await using var jobs = year.QueryJobDetails(rules.Attribute, JobStates.Blocked, Ct);
        var job = await jobs.SingleAsync(Ct);

        Assert.True(job.State.IsBlockedByMissingFact);
        Assert.False(job.State.IsBlockedByJobAbove);
        Assert.Empty(job.Changes);
        Assert.Empty(job.JobsAbove);
        var missing = Assert.Single(job.MissingInputs);
        Assert.Equal(expected: "Classifications", actual: missing.Name);
        var page = Assert.Single(missing.FactsWithoutMatch)
            .As<ScanPage>();
        Assert.Equal(expected: 2, actual: page.Key.Number);
        Assert.Equal(
            expected: "Classifications for ScanPage { Key.Pdf = ion.pdf, Key.Number = 2 }",
            actual: missing.ToString());

        await using var failed = year.QueryJobDetails(rules.Classify, JobStates.Failed, Ct);
        var failure = await failed.SingleAsync(Ct);
        Assert.Equal(expected: "OCR crashed", actual: failure.Error);
        Assert.Contains("no text", failure.ErrorDetails, StringComparison.Ordinal);
    }

    [Fact]
    public async Task DetailsTellWhatChanged()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        var (rules, year) = (database.Declarations, database.Partition);
        await database.Record(new Scan(Ion, PageCount: 2));
        await database.RunAll();
        await database.EnterName(page: 1, "Ion");

        await using (var jobs = year.QueryJobDetails(rules.Attribute, JobStates.Stale, Ct))
        {
            var job = await jobs.SingleAsync(Ct);
            Assert.True(job.Reasons.InputsChanged);
            Assert.Empty(job.MissingInputs);
            var change = Assert.Single(job.Changes);
            Assert.Equal(expected: "Classifications", actual: change.Name);
            var before = Read<Classification>(change.Before);
            var after = Read<Classification>(change.After);
            Assert.Null(before.Name);
            Assert.Equal(expected: "Ion", actual: after.Name);
        }

        await database.RunAll();
        await database.Record(new Scan(Ion, PageCount: 3));
        await using (var jobs = year.QueryJobDetails(AllStates, Ct))
        {
            var found = await jobs.ToListAsync(Ct);
            Assert.Equal(
                expected:
                [
                    "split(ion.pdf): Stale",
                    "classify(ion.pdf, 1): PotentiallyAffected",
                    "classify(ion.pdf, 2): PotentiallyAffected",
                    "attribute(ion.pdf): PotentiallyAffected",
                ],
                actual: found.Select(static job => job.ToString()));
            var change = Assert.Single(found[0].Changes);
            var before = Read<Scan>(change.Before);
            var after = Read<Scan>(change.After);
            Assert.Equal(expected: 2, actual: before.PageCount);
            Assert.Equal(expected: 3, actual: after.PageCount);
            var above = found[3].JobsAbove.Select(static job => job.ToString());
            // Its first page reads what was entered, whatever the job outputs.
            Assert.Equal(expected: ["split(ion.pdf)", "classify(ion.pdf, 2)"], actual: above);
        }
    }

    [Fact]
    public async Task DetailsTellWhichFactsCameAndWent()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        var (rules, year) = (database.Declarations, database.Partition);
        await database.Record(new Scan(Ion, PageCount: 2));
        await database.RunAll();

        await database.Record(new Scan(Ion, PageCount: 3));
        await database.RunAll(failing: 3);
        await using (var jobs = year.QueryJobDetails(rules.Attribute, JobStates.Stale, Ct))
        {
            var job = await jobs.SingleAsync(Ct);
            var change = Assert.Single(job.Changes);
            Assert.Null(change.Before);
            Assert.NotNull(change.After);
            Assert.Equal(
                expected: "Pages: nothing -> ScanPage { Key.Pdf = ion.pdf, Key.Number = 3, Text = body }",
                actual: change.ToString());
        }

        await database.Record(new Scan(Ion, PageCount: 1));
        var onlySplit = new ExecuteAllOptions
        {
            Rules = [rules.Split.RunWith(ThesisJobs.Split, chunkSize: 1)],
            WithoutRules = [rules.Classify, rules.Attribute],
        };
        await using (var run = await year.StartRun(Ct))
        {
            await run.ExecuteAll(onlySplit, Ct);
            await run.Finish(Ct);
        }
        await using (var jobs = year.QueryJobDetails(rules.Attribute, JobStates.Stale, Ct))
        {
            var job = await jobs.SingleAsync(Ct);
            Assert.Equal(expected: ["Pages", "Classifications"], actual: job.Changes.Select(static it => it.Name));
            Assert.All(job.Changes, static it => Assert.NotNull(it.Before));
            Assert.All(job.Changes, static it => Assert.Null(it.After));
        }
    }

    [Fact]
    public async Task JobsAreFilteredByTheKeyOfTheirAnchor()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        var (rules, year) = (database.Declarations, database.Partition);
        var ion = new Scan(Ion, PageCount: 2);
        var ana = new Scan("ana.pdf", PageCount: 1);
        await database.Record(ion, ana);
        await database.RunAll();

        var ofIon = rules.Classify.Filter(static inputs => inputs.Page.Key.Pdf == Ion);
        Assert.Equal(
            expected: ["classify(ion.pdf, 1): UpToDate", "classify(ion.pdf, 2): UpToDate"],
            actual: await Print(year.QueryJobs(rules.Classify, AllStates, ofIon, Ct)));
        // The library itself checks this, since the engine cannot.
#pragma warning disable FL0013
        var later = rules.Classify.Filter(static inputs => inputs.Page.Key.Number > 1);
#pragma warning restore FL0013
        Assert.Equal(
            expected: ["classify(ion.pdf, 2): UpToDate"],
            actual: await Print(year.QueryJobDetails(rules.Classify, AllStates, later, Ct)));
        Assert.Empty(await Print(year.QueryJobs(rules.Classify, JobStates.Stale, later, Ct)));
    }

    [Fact]
    public async Task ManyJobsAreReadInPages()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        var (rules, year) = (database.Declarations, database.Partition);
        const int count = 700;
        await database.Record(new Scan(Ion, PageCount: count));
        await database.RunAll();

        await using var jobs = year.QueryJobs(rules.Classify, JobStates.UpToDate, Ct);
        var numbers = await jobs
            .Select(static job => job.Inputs.Page.Key.Number)
            .ToListAsync(Ct);

        Assert.Equal(expected: Enumerable.Range(1, count), actual: numbers.Order());
    }

    [Fact]
    public async Task JobsCannotBeReadAfterTheResultIsDisposed()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        await database.Record(new Scan(Ion, PageCount: 1));
        var jobs = database.Partition.QueryJobDetails(database.Declarations.Split, JobStates.Stale, Ct);
        var job = await jobs.SingleAsync(Ct);
        await jobs.DisposeAsync();

        Assert.Throws<ObjectDisposedException>(() => job.State);
        Assert.Throws<ObjectDisposedException>(() => job.Inputs.Pdf.Path.GetValue());
        Assert.Throws<InvalidOperationException>(() => default(JobStatus).State);
        Assert.Throws<InvalidOperationException>(() => default(InputChange).Name);
        Assert.Throws<InvalidOperationException>(() => default(MissingInput).Name);
        Assert.Throws<InvalidOperationException>(() => default(MissingInput).FactsWithoutMatch);
        Assert.Throws<InvalidOperationException>(() => default(JobDetails<SplitInputs>).Inputs);
    }

    [Fact]
    public async Task WrongArgumentsAreRefused()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        await using var other = await PageOwnerRules.CreateDatabase();
        var (rules, year) = (database.Declarations, database.Partition);

        Assert.Throws<ArgumentException>(() => year.QueryJobs(default, Ct));
        Assert.Throws<ArgumentException>(() => year.QueryJobs(other.Declarations.Split, JobStates.Stale, Ct));
        Assert.Throws<ArgumentException>(() => year.QueryJobs(rules.Split, JobStates.Stale, filter: default, Ct));
    }
}

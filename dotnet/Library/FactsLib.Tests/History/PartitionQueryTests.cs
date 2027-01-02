namespace FactsLib.Tests;

/// <summary>Queries only return what is in their partition.</summary>
public sealed class PartitionQueryTests
{
    private const string Ion = PageOwnerRules.Ion;

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task QueriesLeaveOutOtherPartitions()
    {
        await using var database = await PageOwnerRules.CreateDatabase();
        var (rules, year) = (database.Declarations, database.Partition);
        await database.Record(new Scan(Ion, PageCount: 2));
        await database.RunAll();
        await using var other = await database.OpenOtherPartition();
        using (var changes = other.NewChangeSet())
        {
            changes.Record(new Scan(Ion, PageCount: 5));
            await changes.Save(Ct);
        }

        await using var jobs = year.QueryJobs(JobStates.UpToDate | JobStates.Stale, Ct);
        Assert.Equal(
            expected: ["split(ion.pdf)", "classify(ion.pdf, 1)", "classify(ion.pdf, 2)", "attribute(ion.pdf)"],
            actual: await jobs
                .Select(static job => job.Job.ToString())
                .ToListAsync(Ct));
        await using var otherJobs = other.QueryJobs(JobStates.Stale, Ct);
        var states = await otherJobs
            .Select(static job => job.ToString())
            .ToListAsync(Ct);
        Assert.Equal(expected: "split(ion.pdf): Stale", actual: states[0]);

        await using var runs = year.QueryRuns(Ct);
        var run = await runs.SingleAsync(Ct);
        await using var otherRuns = other.QueryRuns(Ct);
        Assert.Empty(await otherRuns.ToListAsync(Ct));

        var ofPdf = rules.Split.Filter(static inputs => inputs.Pdf.Path == Ion);
        await using var attempts = year.QueryAttempts(rules.Split, ofPdf, Ct);
        Assert.Single(await attempts.ToListAsync(Ct));
        await using var ofRule = other.QueryAttempts(rules.Split, Ct);
        await using var ofJob = other.QueryAttempts(rules.Split, ofPdf, Ct);
        await using var ofRun = other.QueryAttempts(run.Id, Ct);
        Assert.Empty(await ofRule.ToListAsync(Ct));
        Assert.Empty(await ofJob.ToListAsync(Ct));
        Assert.Empty(await ofRun.ToListAsync(Ct));

        var page = PageOwnerRules.Page(1);
        using var lineage = await year.QueryLineage(page, Ct);
        using var otherLineage = await other.QueryLineage(page, Ct);
        Assert.NotNull(lineage);
        Assert.Null(otherLineage);
    }
}

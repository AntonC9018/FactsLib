namespace FactsLib.Tests;

/// <summary>Compares what queries say of jobs, attempts, runs and lineages with <see cref="RunningModel" />.</summary>
internal static class ModelQueryChecks
{
    private static readonly JobStates AllStates =
        JobStates.UpToDate | JobStates.PotentiallyAffected | JobStates.Stale;

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    internal static async Task AssertSameQueries(Partition partition, RunningModel model)
    {
        await AssertSameJobs(partition, model);
        await AssertSameHistory(partition, model);
        await AssertSameLineages(partition, model);
    }

    private static async Task AssertSameJobs(Partition partition, RunningModel model)
    {
        var expected = model.JobStatuses.Select(Print);
        await using var jobs = partition.QueryJobDetails(AllStates, Ct);
        var found = jobs.Select(
            static job =>
            {
                Assert.Equal(expected: job.Reasons.InputsChanged, actual: job.Changes.Count > 0);
                return Print(NewStatus(job));
            });
        var actual = await found.ToListAsync(Ct);
        Assert.Equal(expected: expected.Order(StringComparer.Ordinal), actual: actual.Order(StringComparer.Ordinal));
    }

    private static RunningModel.ModelJobStatus NewStatus(JobDetails job)
    {
        return new RunningModel.ModelJobStatus(
            job.Job.ToString(),
            job.State,
            job.Reasons,
            MissingInputs: job.MissingInputs.SelectMany(PrintMissing).ToList(),
            JobsAbove: job.JobsAbove.Select(static above => above.ToString()).ToList());
    }

    private static IEnumerable<string> PrintMissing(MissingInput input)
    {
        return input.FactsWithoutMatch
            .Select(fact => $"{input.Name} for {fact}")
            .DefaultIfEmpty(input.Name);
    }

    private static string Print(RunningModel.ModelJobStatus job)
    {
        var missing = string.Join(", ", job.MissingInputs.Order(StringComparer.Ordinal));
        var above = string.Join(", ", job.JobsAbove.Order(StringComparer.Ordinal));
        return $"{job.Job}: {job.States}; because {job.Reasons}; missing {missing}; below {above}";
    }

    private static async Task AssertSameHistory(Partition partition, RunningModel model)
    {
        await using var query = partition.QueryRuns(Ct);
        var runs = await query.ToListAsync(Ct);
        var runEndings = runs.Select(static run => run.Ending?.ToString());
        var expectedRuns = model.Runs
            .Select(static ending => ending?.ToString())
            .Reverse();
        Assert.Equal(expected: expectedRuns, actual: runEndings);
        if (runs is [])
        {
            return;
        }

        await using var attempts = partition.QueryAttemptDetails(runs[0].Id, Ct);
        var found = attempts.Select(static attempt => $"{attempt.Job}: {attempt.Ending}; because {attempt.Reasons}");
        var expected = model.Attempts
            .Where(attempt => attempt.Run == runs.Count)
            .Select(static attempt => $"{attempt.Job}: {attempt.Ending}; because {attempt.Reasons}")
            .Reverse();
        Assert.Equal(expected: expected, actual: await found.ToListAsync(Ct));
    }

    private static async Task AssertSameLineages(Partition partition, RunningModel model)
    {
        await AssertSameLineages(partition, model.Pages, ScanPage.NewKey, Split);
        await AssertSameLineages(partition, model.Classifications, Classification.NewKey, Classify);
        await AssertSameLineages(partition, model.Reviews, Review.NewKey, ReviewAgain);
        await AssertSameLineages(partition, model.Gatherings, Gathering.NewKey, Gather);

        static IEnumerable<ScanPage> Split(LineageJob job)
        {
            var scan = ReadOne<Scan>(job, "Pdf");
            return RunningModel.SplitScan(scan!);
        }

        static IEnumerable<Classification> Classify(LineageJob job)
        {
            var page = ReadOne<ScanPage>(job, "Page");
            return [RunningModel.ClassifyPage(page!)];
        }

        static IEnumerable<Review> ReviewAgain(LineageJob job)
        {
            var page = ReadOne<ScanPage>(job, "Page")!;
            var last = ReadOne<ScanPage>(job, "Last")!;
            var twin = ReadOne<ScanPage>(job, "Twin");
            return [new Review(page.Key, LastNumber: last.Key.Number, Twin: twin?.Key.ToString())];
        }

        static IEnumerable<Gathering> Gather(LineageJob job)
        {
            var page = ReadOne<ScanPage>(job, "Page")!;
            var others = Read<ScanPage>(job, "Others");
            var classifications = Read<Classification>(job, "Classifications");
            var named = Read<ScanPage>(job, "Named");
            var twins = Read<Classification>(job, "Twins");
            var counted = Read<Classification>(job, "Counted");
            var gathering = ReviewRules.NewGathering(
                page.Key,
                others: others.Select(static other => other.Key),
                classifications,
                named: named.Select(static it => it.Key),
                twins: twins.Select(static twin => twin.Page),
                counted: counted.Select(static it => it.Page));
            return [gathering];
        }
    }

    /// <summary>Checks who made each fact, and that running the rule on what the job read gives the fact again.</summary>
    private static async Task AssertSameLineages<TFact>(
        Partition partition,
        ModelKind<PageKey, TFact> model,
        Func<PageKey, FactKey<TFact, PageKey>> newKey,
        Func<LineageJob, IEnumerable<TFact>> runAgain) where TFact : class
    {
        foreach (var (key, value) in model.Current.ToList())
        {
            using var graph = await partition.QueryLineage(newKey(key), Ct);
            Assert.NotNull(graph);
            var holder = model.FindHolder(key);
            Assert.Equal(expected: holder, actual: graph.Start.MadeBy?.ToString());
            Assert.Equal(expected: holder is null, actual: graph.Start.IsManual);
            Assert.Equal(expected: value, actual: ReadFact<TFact>(graph.Start));
            if (graph.Start.MadeBy is { } job)
            {
                Assert.Contains(value, runAgain(job));
            }
        }
    }

    private static List<TFact> Read<TFact>(LineageJob job, string input) where TFact : class
    {
        return job.Reads
            .Where(read => read.Input == input)
            .SelectMany(static read => read.Facts)
            .Select(ReadFact<TFact>)
            .ToList();
    }

    private static TFact? ReadOne<TFact>(LineageJob job, string input) where TFact : class =>
        Read<TFact>(job, input).SingleOrDefault();

    private static TFact ReadFact<TFact>(LineageFact fact) where TFact : class
    {
        return fact.Fact
            .As<TFact>()
            .GetValue();
    }
}

using static FactsLib.Tests.JobQueries;

namespace FactsLib.Tests;

/// <summary>Compares what queries say of jobs, attempts, runs and lineages with <see cref="RunningModel" />.</summary>
internal static class ModelQueryChecks
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    internal static async Task AssertSameQueries(RuleDatabase<ReviewRules> database, RunningModel model, int step)
    {
        var (rules, partition) = (database.Declarations, database.Partition);
        await AssertSameJobs(partition, rules, model, step);
        await AssertSameHistory(partition, model);
        await AssertSameLineages(partition, model);
    }

    private static async Task AssertSameJobs(Partition partition, ReviewRules rules, RunningModel model, int step)
    {
        var expected = model.JobStatuses.ToList();
        await using var details = partition.QueryJobDetails(AllStates, Ct);
        var found = await details.ToListAsync(Ct);
        Assert.All(found, AssertHasChanges);
        AssertSameRows(
            expected: expected.Select(PrintDetails),
            actual: found.Select(NewStatus).Select(PrintDetails));

        // Each of these takes as long as the query above, so each step has one of them.
        switch (step % 4)
        {
            case 0:
                await using (var jobs = partition.QueryJobs(AllStates, Ct))
                {
                    var summaries = jobs.Select(static job => $"{job}; because {job.Reasons}; {job.Error}");
                    Assert.Equal(
                        expected: found.Select(static job => $"{job}; because {job.Reasons}; {job.Error}"),
                        actual: await summaries.ToListAsync(Ct));
                }
                break;
            case 1:
                var stopped = expected.Where(static job => job.States.IsFailed || job.States.IsBlocked);
                var failedOrBlocked = JobStates.Failed | JobStates.Blocked;
                await AssertSameStates(stopped, partition.QueryJobs(failedOrBlocked, Ct));
                break;
            case 2:
                var reviews = expected.Where(static job => IsOf(job: job.Job, start: "review("));
                await AssertSameStates(reviews, partition.QueryJobs(rules.Review, AllStates, Ct));
                break;
            default:
                const string ofPdfA = "classify(a,";
                var ofA = rules.Thesis.Classify.Filter(static inputs => inputs.Page.Key.Pdf == "a");
                var staleOfA = expected.Where(static job => IsOf(job: job.Job, start: ofPdfA) && job.States.IsStale);
                await AssertSameStates(staleOfA, partition.QueryJobs(rules.Thesis.Classify, JobStates.Stale, ofA, Ct));
                break;
        }
    }

    private static bool IsOf(string job, string start) => job.StartsWith(start, StringComparison.Ordinal);

    private static void AssertSameRows(IEnumerable<string> expected, IEnumerable<string> actual) =>
        Assert.Equal(expected: expected.Order(StringComparer.Ordinal), actual: actual.Order(StringComparer.Ordinal));

    private static async Task AssertSameStates<T>(
        IEnumerable<RunningModel.ModelJobStatus> expected,
        QueryResult<T> jobs)
    {
        var actual = await Print(jobs);
        AssertSameRows(expected: expected.Select(static job => $"{job.Job}: {job.States}"), actual: actual);
    }

    private static void AssertHasChanges(JobDetails job)
    {
        if (job.Reasons.InputsChanged && job.Changes.Count == 0)
        {
            // Its twin was not there, and now there are several.
            Assert.Equal(expected: "review", actual: job.Job.Rule.Name);
            return;
        }
        Assert.Equal(expected: job.Reasons.InputsChanged, actual: job.Changes.Count > 0);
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

    private static string PrintDetails(RunningModel.ModelJobStatus job)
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

        var ofLastRun = model.Attempts.Where(attempt => attempt.Run == runs.Count);
        await using var details = partition.QueryAttemptDetails(runs[0].Id, Ct);
        var found = details.Select(static attempt => $"{attempt}; because {attempt.Reasons}");
        var expected = ofLastRun
            .Select(PrintAttempt)
            .Reverse();
        Assert.Equal(expected: expected, actual: await found.ToListAsync(Ct));

        await using var attempts = partition.QueryAttempts(runs[0].Id, Ct);
        var errors = attempts.Select(static attempt => (attempt.Version.Value, attempt.Error));
        var expectedErrors = ofLastRun.Reverse()
            .ToList();
        var index = 0;
        await foreach (var (version, error) in errors)
        {
            var same = expectedErrors[index];
            index++;
            Assert.Equal(expected: same.Version, actual: version);
            AssertSameError(same.Failure, error);
        }
        Assert.Equal(expected: expectedErrors.Count, actual: index);
    }

    /// <summary>Checks the attempts of each rule in all runs. They only grow, so once at the end is enough.</summary>
    internal static async Task AssertSameAttempts(RuleDatabase<ReviewRules> database, RunningModel model)
    {
        var (rules, partition) = (database.Declarations, database.Partition);
        await AssertSame("split", partition.QueryAttemptDetails(rules.Thesis.Split, Ct));
        await AssertSame("classify", partition.QueryAttemptDetails(rules.Thesis.Classify, Ct));
        await AssertSame("review", partition.QueryAttemptDetails(rules.Review, Ct));
        await AssertSame("gather", partition.QueryAttemptDetails(rules.Gather, Ct));

        async Task AssertSame<TInputs>(string rule, QueryResult<AttemptDetails<TInputs>> attempts) where TInputs : notnull
        {
            await using var result = attempts;
            var found = result.Select(static attempt => $"{attempt}; because {attempt.Reasons}");
            var expected = model.Attempts
                .Where(attempt => attempt.Rule == rule)
                .Select(PrintAttempt)
                .Reverse();
            Assert.Equal(expected: expected, actual: await found.ToListAsync(Ct));
        }
    }

    private static string PrintAttempt(RunningModel.ModelAttempt attempt) =>
        $"{attempt.Job}: {attempt.Ending?.ToString() ?? "Running"}; because {attempt.Reasons}";

    private static void AssertSameError(SavedFailure? failure, string? error)
    {
        switch (failure)
        {
            case null:
                Assert.Null(error);
                break;
            case SavedFailure.Host:
                Assert.Equal(expected: RunningModel.FailureText, actual: error);
                break;
            case SavedFailure.NoResult or SavedFailure.SeveralFound:
                Assert.NotNull(error);
                break;
            default:
                throw new InvalidOperationException("Unknown failure.");
        }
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
            var classification = ReadOne<Classification>(job, "Classification")!;
            Assert.Equal(expected: page.Key, actual: classification.Page);
            if (twin is not null)
            {
                Assert.Equal(expected: classification.Name, actual: twin.Text);
            }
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
            AssertInOrder(graph);
        }

        // No scan has so many pages.
        var missing = new PageKey("a", Number: 100);
        Assert.Null(await partition.QueryLineage(newKey(missing), Ct));
    }

    /// <summary>Checks that each job comes after those that made what it read.</summary>
    private static void AssertInOrder(Lineage graph)
    {
        var earlier = new HashSet<LineageJob>();
        foreach (var job in graph.Jobs)
        {
            var makers = job.Reads
                .SelectMany(static read => read.Facts)
                .Select(static fact => fact.MadeBy)
                .OfType<LineageJob>();
            Assert.All(makers, maker => Assert.Contains(maker, earlier));
            earlier.Add(job);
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

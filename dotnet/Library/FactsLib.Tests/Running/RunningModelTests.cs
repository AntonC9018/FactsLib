using FactsLib.Native;

namespace FactsLib.Tests;

/// <summary>Changes facts and runs rules at random, and compares the results with <see cref="RunningModel" />.</summary>
public sealed class RunningModelTests
{
    private const int StepCount = 200;

    private static readonly string[] Paths = ["a1", "a2", "a3", "b1", "b2", "c1"];

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task RandomRunsMatchTheModel()
    {
        var endings = new HashSet<(SavedEnding? Ending, SavedFailure? Failure)>();
        var differences = new SortedSet<string>(StringComparer.Ordinal);
        var comparisons = Enumerable.Range(start: 2, count: 6)
            .Select(StartComparison);
        foreach (var model in await Task.WhenAll(comparisons))
        {
            endings.UnionWith(model.Attempts.Select(static attempt => (attempt.Ending, attempt.Failure)));
            differences.UnionWith(model.Differences);
        }
        // Otherwise the model would not say much. One seed alone can miss an ending.
        Assert.Equal(expected: 7, actual: endings.Count(static attempt => attempt.Ending is not null));
        Assert.Equal(
            expected:
            [
                "CanAddFacts",
                "CanAddFacts, Failed",
                "ExcludeAllFailed",
                "Failed",
                "Include",
                "classify downstream",
                "classify upstream",
                "gather downstream",
                "gather upstream",
                "not OfCurrentFacts",
                "review downstream",
                "review upstream",
                "split downstream",
                "split upstream",
            ],
            actual: differences);

        static Task<RunningModel> StartComparison(int seed) => Task.Run(() => CompareRandomRuns(seed), Ct);
    }

    private static async Task<RunningModel> CompareRandomRuns(int seed)
    {
        var random = new Random(seed);
        var model = new RunningModel();
        var ran = new List<string>();
        var reports = new List<ModelReport>();
        var runCount = 0;
        var gatheringCount = 0;
        var collisionCount = 0;
        var outdatedCount = 0;
        var database = await RuleDatabase<ReviewRules>.Create(
            static facts => new ReviewRules(facts),
            shuffleSeed: (ulong) seed);
        try
        {
            for (var step = 0; step < StepCount; step++)
            {
                switch (random.Next(16))
                {
                    case < 4:
                        var path = Pick(random);
                        var pageCount = random.Next(4);
                        var scanner = random.Next(2) == 0 ? null : "Canon";
                        var scan = new Scan(Path: path, pageCount, Scanner: scanner);
                        model.Record(scan);
                        await database.Record(scan);
                        break;
                    case 4:
                        await Retract(database, model, Pick(random));
                        break;
                    case 5:
                        model.ClassifyVersion++;
                        database = await database.Reopen(
                            facts => new ReviewRules(facts, classifyVersion: model.ClassifyVersion));
                        break;
                    case < 9:
                        await ChangePage(database, model, random);
                        break;
                    case 9:
                        await ChangeClassification(database, model, random);
                        break;
                    case 10:
                        await RequestRerun(database, model, random);
                        break;
                    default:
                        runCount++;
                        if (await RunTwice(database, model, ran, reports, random, runCount) is { } copy)
                        {
                            database = await database.OpenCopy(
                                copy,
                                facts => new ReviewRules(facts, classifyVersion: model.ClassifyVersion));
                        }
                        break;
                }
                Assert.Equal(expected: model.Reports, actual: reports);
                await AssertSame(database, model, ran, step);
                gatheringCount += model.Gatherings.Current.Count();
                collisionCount += model.Pages.Collisions.Count();
                outdatedCount += model.Pages.OutdatedEntries.Count();
            }
            await ModelQueryChecks.AssertSameAttempts(database, model);
        }
        catch
        {
            TestContext.Current.TestOutputHelper?.WriteLine($"Seed {seed} failed.");
            throw;
        }
        finally
        {
            await database.DisposeAsync();
        }

        // Otherwise the model would not say much.
        Assert.NotEqual(expected: 0, actual: gatheringCount);
        Assert.NotEqual(expected: 0, actual: collisionCount);
        Assert.NotEqual(expected: 0, actual: outdatedCount);
        return model;
    }

    private static string Pick(Random random) => Paths[random.Next(Paths.Length)];

    private static async Task Retract(RuleDatabase<ReviewRules> database, RunningModel model, string path)
    {
        model.Retract(path);
        using var changes = database.Partition.NewChangeSet();
        changes.Retract(Scan.NewKey(path));
        await changes.Save(Ct);
    }

    private static PageKey PickPage(Random random)
    {
        var pdf = Pick(random)[..1];
        var number = random.Next(minValue: 1, maxValue: 4);
        return new PageKey(pdf, number);
    }

    /// <summary>Enters a page, retracts it, or withdraws that.</summary>
    private static async Task ChangePage(RuleDatabase<ReviewRules> database, RunningModel model, Random random)
    {
        var key = PickPage(random);
        using var changes = database.Partition.NewChangeSet();
        ChangeCounts expected;
        switch (random.Next(4))
        {
            case < 2:
                // The first is also what a job can output.
                var text = random.Next(2) == 0 ? "single page" : "typed";
                var page = new ScanPage(key, text);
                expected = model.EnterPage(key, page);
                changes.AddManualEntry(page);
                break;
            case 2:
                expected = model.EnterPage(key, page: null);
                changes.Retract(ScanPage.NewKey(key));
                break;
            default:
                expected = model.Pages.Withdraw(key);
                changes.WithdrawManualEntry(ScanPage.NewKey(key));
                break;
        }
        Assert.Equal(expected: expected, actual: await changes.Save(Ct));
    }

    /// <inheritdoc cref="ChangePage" />
    private static async Task ChangeClassification(
        RuleDatabase<ReviewRules> database,
        RunningModel model,
        Random random)
    {
        var key = PickPage(random);
        using var changes = database.Partition.NewChangeSet();
        ChangeCounts expected;
        switch (random.Next(3))
        {
            case 0:
                var type = random.Next(2) == 0 ? DocType.Title : DocType.Other;
                var entered = new Classification(key, type, Name: "typed", Count: random.Next(3));
                expected = model.EnterClassification(key, entered);
                changes.AddManualEntry(entered);
                break;
            case 1:
                expected = model.EnterClassification(key, value: null);
                changes.Retract(Classification.NewKey(key));
                break;
            default:
                expected = model.Classifications.Withdraw(key);
                changes.WithdrawManualEntry(Classification.NewKey(key));
                break;
        }
        Assert.Equal(expected: expected, actual: await changes.Save(Ct));
    }

    private static async Task RequestRerun(RuleDatabase<ReviewRules> database, RunningModel model, Random random)
    {
        using var changes = database.Partition.NewChangeSet();
        bool exists;
        IRule rule;
        if (random.Next(2) == 0)
        {
            var path = Pick(random);
            exists = model.RequestSplit(path);
            rule = database.Declarations.Thesis.Split;
            changes.RequestRerun(rule, Scan.NewKey(path));
        }
        else
        {
            var page = PickPage(random);
            exists = model.RequestClassify(page);
            rule = database.Declarations.Thesis.Classify;
            changes.RequestRerun(rule, ScanPage.NewKey(page));
        }
        if (!exists)
        {
            var error = await Assert.ThrowsAsync<JobNotFoundException>(() => changes.Save(Ct));
            Assert.Same(expected: rule, actual: error.Rule);
            return;
        }
        var counts = await changes.Save(Ct);
        Assert.Equal(expected: Counts.Of(rerunRequests: 1), actual: counts);
    }

    /// <summary>
    /// The second pass is in the same run, so it does not try the failed jobs again. If the process should crash, this
    /// returns the path of the database that it leaves behind.
    /// </summary>
    private static async Task<string?> RunTwice(
        RuleDatabase<ReviewRules> database,
        RunningModel model,
        List<string> ran,
        List<ModelReport> reports,
        Random random,
        int runNumber)
    {
        model.StartRun();
        await using var run = await database.Partition.StartRun(Ct);
        for (var i = 0; i < 2; i++)
        {
            var actionSeed = random.Next();
            var splitChunkSize = random.Next(minValue: 1, maxValue: 4);
            var classifyChunkSize = random.Next(minValue: 1, maxValue: 6);
            var reviewChunkSize = random.Next(minValue: 1, maxValue: 6);
            var gatherChunkSize = random.Next(minValue: 1, maxValue: 6);
            var withoutClassify = random.Next(5) == 0;
            var closure = random.Next(2) == 0 ? null : ChooseClosure(random);
            var blockingFlags = random.Next(2) == 0
                ? FactsBlockingJobs.OfCurrentFacts
                : (FactsBlockingJobs) random.Next(16);
            var failedJobs = random.Next(2) == 0 ? default : (FailedJobs) random.Next(3);
            var pass = new ModelPass
            {
                Run = runNumber,
                SplitChunkSize = splitChunkSize,
                ClassifyChunkSize = classifyChunkSize,
                ReviewChunkSize = reviewChunkSize,
                GatherChunkSize = gatherChunkSize,
                WithoutClassify = withoutClassify,
                Closure = closure,
                BlockedBy = new BlockingJobs(blockingFlags),
                FailedJobs = failedJobs,
                ChooseAction = name => ChooseAction(actionSeed, name),
            };
            var ending = model.Execute(pass);

            var options = GetOptions(database, pass, ran, reports);
            switch (ending)
            {
                case PassEnding.ReachedEnd:
                    await run.ExecuteAll(options, Ct);
                    break;
                case PassEnding.Threw:
                    await Assert.ThrowsAsync<TimeoutException>(() => run.ExecuteAll(options, Ct));
                    break;
                case PassEnding.Crashed:
                    var crash = await Assert.ThrowsAsync<CrashException>(() => run.ExecuteAll(options, Ct));
                    return crash.DatabasePath;
                default:
                    throw new InvalidOperationException("Unknown ending.");
            }
            if (random.Next(10) == 0)
            {
                // The process can also die between two chunks.
                return database.CopyAsAfterCrash();
            }
        }
        model.FinishRun();
        await run.Finish(Ct);
        return null;
    }

    /// <summary>Starts at one or two facts, which need not exist.</summary>
    private static ModelClosure ChooseClosure(Random random)
    {
        var names = new List<string>();
        var keys = new List<FactKey>();
        for (var count = random.Next(minValue: 1, maxValue: 3); count > 0; count--)
        {
            var page = PickPage(random);
            switch (random.Next(5))
            {
                case 0:
                    var path = Pick(random);
                    names.Add(RunningModel.NameFact(path));
                    keys.Add(Scan.NewKey(path));
                    break;
                case 1:
                    names.Add(RunningModel.NameFact<ScanPage>(page));
                    keys.Add(ScanPage.NewKey(page));
                    break;
                case 2:
                    names.Add(RunningModel.NameFact<Classification>(page));
                    keys.Add(Classification.NewKey(page));
                    break;
                case 3:
                    names.Add(RunningModel.NameFact<Review>(page));
                    keys.Add(Review.NewKey(page));
                    break;
                default:
                    names.Add(RunningModel.NameFact<Gathering>(page));
                    keys.Add(Gathering.NewKey(page));
                    break;
            }
        }
        var isDownstream = random.Next(2) == 0;
        var closure = isDownstream ? Closure.Downstream(keys) : Closure.Upstream(keys);
        return new ModelClosure(names, IsDownstream: isDownstream, closure);
    }

    private sealed class ReportCollector(List<ModelReport> reports) : IProgress<RunProgress>
    {
        public void Report(RunProgress value) => reports.Add(ModelReport.Of(value));
    }

    /// <summary>Stands for the end of the process, which leaves a database behind.</summary>
    private sealed class CrashException(string databasePath) : Exception
    {
        internal string DatabasePath { get; } = databasePath;
    }

    /// <summary>The same for the same job, however many jobs were asked about before.</summary>
    private static JobAction ChooseAction(int seed, string name)
    {
        var jobSeed = name.Aggregate(seed, static (sum, letter) => unchecked((sum * 31) + letter));
        return new Random(jobSeed).Next(40) switch
        {
            0 or 1 => JobAction.Throw,
            2 => JobAction.Crash,
            < 6 => JobAction.Fail,
            < 10 => JobAction.ReportNothing,
            < 16 => JobAction.ChangeAndComplete,
            _ => JobAction.Complete,
        };
    }

    private static ExecuteAllOptions GetOptions(
        RuleDatabase<ReviewRules> database,
        ModelPass pass,
        List<string> ran,
        List<ModelReport> reports)
    {
        var rules = database.Declarations.Thesis;
        var split = rules.Split.RunWith(
            async (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    var scan = job.Inputs.Pdf.GetValue();
                    var name = RunningModel.NameOf(scan);
                    var pages = RunningModel.SplitScan(scan);
                    if (pass.ChooseAction(name) == JobAction.ChangeAndComplete)
                    {
                        await database.Record(RunningModel.ChangeScan(scan));
                    }
                    Do(job, name, pages);
                }
            },
            pass.SplitChunkSize);
        var classify = rules.Classify.RunWith(
            (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    var page = job.Inputs.Page.GetValue();
                    var name = RunningModel.NameOf(page.Key);
                    var classification = RunningModel.ClassifyPage(page);
                    Do(job, name, classification);
                }
                return Task.CompletedTask;
            },
            pass.ClassifyChunkSize);
        var review = database.Declarations.Review.RunWith(
            async (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    var classification = job.Inputs.Classification.GetValue();
                    var name = RunningModel.NameOfReview(classification.Page);
                    var output = ReviewRules.ReviewOf(job);
                    if (pass.ChooseAction(name) == JobAction.ChangeAndComplete)
                    {
                        using var changes = database.Partition.NewChangeSet();
                        changes.AddManualEntry(RunningModel.ChangeClassification(classification));
                        await changes.Save(Ct);
                    }
                    Do(job, name, output);
                }
            },
            pass.ReviewChunkSize);
        var gather = database.Declarations.Gather.RunWith(
            (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    var name = RunningModel.NameOfGather(job.Inputs.Page.Key.GetValue());
                    var output = ReviewRules.GatheringOf(job);
                    Do(job, name, output);
                }
                return Task.CompletedTask;
            },
            pass.GatherChunkSize);
        return new ExecuteAllOptions
        {
            Rules = pass.WithoutClassify ? [gather, review, split] : [gather, review, classify, split],
            WithoutRules = pass.WithoutClassify ? [rules.Classify] : [],
            Closure = pass.Closure?.Closure,
            BlockedBy = pass.BlockedBy,
            FailedJobs = pass.FailedJobs,
            Progress = new ReportCollector(reports),
        };

        void Do<TInputs, TOutput>(Job<TInputs, TOutput> job, string name, TOutput output) where TInputs : notnull
        {
            ran.Add(name);
            switch (pass.ChooseAction(name))
            {
                case JobAction.Complete or JobAction.ChangeAndComplete:
                    job.Complete(output);
                    break;
                case JobAction.Fail:
                    job.Fail(RunningModel.FailureText);
                    break;
                case JobAction.ReportNothing:
                    break;
                case JobAction.Throw:
                    throw new TimeoutException("The service is down.");
                case JobAction.Crash:
                    throw new CrashException(database.CopyAsAfterCrash());
                default:
                    throw new InvalidOperationException("Unknown action.");
            }
        }
    }

    private static async Task AssertSame(
        RuleDatabase<ReviewRules> database,
        RunningModel model,
        List<string> ran,
        int step)
    {
        Assert.Equal(expected: model.Ran, actual: ran);
        Assert.Equal(expected: model.Runs, actual: database.ReadRuns());
        var attempts = database.ReadAttempts()
            .Select(static attempt => (attempt.Rule, attempt.Ending, attempt.Failure));
        var expectedAttempts = model.Attempts
            .Select(static attempt => (attempt.Rule, attempt.Ending, attempt.Failure));
        Assert.Equal(expected: expectedAttempts, actual: attempts);

        var pages = await database.ReadCurrent<ScanPage>();
        Assert.Equal(expected: Values(model.Pages), actual: pages);
        Assert.Equal(expected: pages, actual: database.ReadPagesInView());
        await AssertSameReports(database, model.Pages, static page => page.Key.GetValue());

        var classifications = await database.ReadCurrent<Classification>();
        Assert.Equal(expected: Values(model.Classifications), actual: classifications);
        Assert.Equal(expected: classifications.Select(static c => c.Page), actual: database.ReadClassifiedPagesInView());
        await AssertSameReports(database, model.Classifications, static fact => fact.Page.GetValue());

        Assert.Equal(expected: Values(model.Reviews), actual: await database.ReadCurrent<Review>());
        Assert.Equal(expected: Values(model.Gatherings), actual: await database.ReadCurrent<Gathering>());

        await ModelQueryChecks.AssertSameQueries(database, model, step);
    }

    private static IEnumerable<TFact> Values<TFact>(ModelKind<PageKey, TFact> model) where TFact : class =>
        model.Current.Select(static fact => fact.Value);

    private static async Task AssertSameReports<TFact>(
        RuleDatabase<ReviewRules> database,
        ModelKind<PageKey, TFact> model,
        Func<Accessor<TFact>, PageKey> readKey) where TFact : class
    {
        await using var entries = database.Partition.QueryManualEntries<TFact>(Ct);
        var readEntries = entries.Select(ToModel);
        Assert.Equal(expected: model.Entries, actual: await readEntries.ToListAsync(Ct));

        await using var outdated = database.Partition.QueryOutdatedManualEntries<TFact>(Ct);
        var readOutdated = outdated.Select(
            entry => new ModelOutdatedEntry(
                ToModel(entry.Entry),
                JobsThen: entry.JobsThen?.GetValue(),
                JobsNow: entry.JobsNow?.GetValue()));
        Assert.Equal(expected: model.OutdatedEntries, actual: await readOutdated.ToListAsync(Ct));

        await using var collisions = database.Partition.QueryCollisions<TFact>(Ct);
        var expected = model.Collisions.ToList();
        var count = 0;
        await foreach (var collision in collisions)
        {
            var same = expected[count];
            count++;
            Assert.Equal(expected: same.Key, actual: readKey(collision.Key));
            Assert.Equal(expected: same.Differs, actual: collision.Differs);
            Assert.Equal(expected: same.HasManualEntry, actual: collision.HasManualEntry);
            var candidates = collision.HeldBack
                .Prepend(collision.Holder)
                .Select(static it => new ModelCandidate(it.Job.ToString(), it.Fact.GetValue()));
            Assert.Equal(expected: same.Candidates, actual: candidates);
        }
        Assert.Equal(expected: expected.Count, actual: count);

        ModelEntry ToModel(ManualEntry<TFact> entry) =>
            new(Key: readKey(entry.Key), Value: entry.Fact?.GetValue());
    }
}

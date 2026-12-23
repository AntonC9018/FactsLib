namespace FactsLib.Tests;

/// <summary>Changes facts and runs rules at random, and compares the results with <see cref="RunningModel" />.</summary>
public sealed class RunningModelTests
{
    private const int StepCount = 100;

    private static readonly string[] Paths = ["a1", "a2", "b1", "c1", "d1"];

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Theory]
    [InlineData(1)]
    [InlineData(2)]
    [InlineData(3)]
    [InlineData(4)]
    [InlineData(5)]
    [InlineData(6)]
    public async Task RandomRunsMatchTheModel(int seed)
    {
        var random = new Random(seed);
        var model = new RunningModel();
        var ran = new List<string>();
        var runCount = 0;
        var database = await ThesisRules.CreateDatabase();
        try
        {
            for (var step = 0; step < StepCount; step++)
            {
                switch (random.Next(10))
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
                            facts => new ThesisRules(facts, classifyVersion: model.ClassifyVersion));
                        break;
                    default:
                        runCount++;
                        if (await RunTwice(database, model, ran, random, runCount) is { } copy)
                        {
                            database = await database.OpenCopy(
                                copy,
                                facts => new ThesisRules(facts, classifyVersion: model.ClassifyVersion));
                        }
                        break;
                }
                await AssertSame(database, model, ran);
            }
        }
        finally
        {
            await database.DisposeAsync();
        }

        // Otherwise the model would not say much.
        var endings = model.Attempts.Select(static attempt => (attempt.Ending, attempt.Failure))
            .Where(static attempt => attempt.Ending is not null)
            .Distinct();
        Assert.Equal(expected: 7, actual: endings.Count());
    }

    private static string Pick(Random random) => Paths[random.Next(Paths.Length)];

    private static async Task Retract(RuleDatabase<ThesisRules> database, RunningModel model, string path)
    {
        model.Retract(path);
        using var changes = database.Partition.NewChangeSet();
        changes.Retract(Scan.NewKey(path));
        await changes.Save(Ct);
    }

    /// <summary>
    /// The second pass is in the same run, so it does not try the failed jobs again. If the process should crash, this
    /// returns the path of the database that it leaves behind.
    /// </summary>
    private static async Task<string?> RunTwice(
        RuleDatabase<ThesisRules> database,
        RunningModel model,
        List<string> ran,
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
            var withoutClassify = random.Next(5) == 0;
            var pass = new ModelPass(
                Run: runNumber,
                SplitChunkSize: splitChunkSize,
                ClassifyChunkSize: classifyChunkSize,
                WithoutClassify: withoutClassify,
                ChooseAction: name => ChooseAction(actionSeed, name));
            var ending = model.Execute(pass);

            var options = GetOptions(database, pass, ran);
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
        RuleDatabase<ThesisRules> database,
        ModelPass pass,
        List<string> ran)
    {
        var rules = database.Declarations;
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
        return new ExecuteAllOptions
        {
            Rules = pass.WithoutClassify ? [split] : [classify, split],
            WithoutRules = pass.WithoutClassify ? [rules.Classify] : [],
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
                    job.Fail("broken");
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

    private static async Task AssertSame(RuleDatabase<ThesisRules> database, RunningModel model, List<string> ran)
    {
        Assert.Equal(expected: model.Ran, actual: ran);
        Assert.Equal(expected: model.Runs, actual: database.ReadRuns());
        var attempts = database.ReadAttempts()
            .Select(static attempt => (attempt.Rule, attempt.Ending, attempt.Failure));
        var expectedAttempts = model.Attempts
            .Select(static attempt => (attempt.Rule, attempt.Ending, attempt.Failure));
        Assert.Equal(expected: expectedAttempts, actual: attempts);

        var pages = await database.ReadCurrent<ScanPage>();
        Assert.Equal(expected: model.Pages.ToHashSet(), actual: pages.ToHashSet());
        Assert.Equal(expected: pages, actual: database.ReadPagesInView());
        var classifications = await database.ReadCurrent<Classification>();
        Assert.Equal(expected: model.Classifications.ToHashSet(), actual: classifications.ToHashSet());
        Assert.Equal(expected: classifications.Select(static c => c.Page), actual: database.ReadClassifiedPagesInView());
    }
}

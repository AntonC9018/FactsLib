namespace FactsLib.Tests;

/// <summary>Running only the jobs in a closure, as in chapter 13 of the guide.</summary>
public sealed class ClosureTests
{
    private const string Ion = "ion.pdf";
    private const string Ana = "ana.pdf";

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private static async Task<RuleDatabase<ThesisRules>> CreateDatabase()
    {
        var database = await ThesisRules.CreateDatabase();
        await RecordScans(database, pagesOfIon: 2, pagesOfAna: 1);
        return database;
    }

    private static Task RecordScans(RuleDatabase<ThesisRules> database, int pagesOfIon, int pagesOfAna)
    {
        Scan[] scans =
        [
            new(Ion, pagesOfIon),
            new(Ana, pagesOfAna),
        ];
        return database.Record(scans);
    }

    [Fact]
    public async Task OnlyWhatAFactAffectsRuns()
    {
        await using var database = await CreateDatabase();

        // The pages that are classified do not exist yet.
        var closure = Closure.Downstream(Scan.NewKey(Ion));
        await Run(database, closure);
        Assert.Equal(expected: ["ion.pdf 1", "ion.pdf 2"], actual: await ReadClassified(database));

        await Run(database, closure: null);
        Assert.Equal(expected: ["ana.pdf 1", "ion.pdf 1", "ion.pdf 2"], actual: await ReadClassified(database));
    }

    [Fact]
    public async Task OnlyWhatAFactIsMadeFromRuns()
    {
        await using var database = await CreateDatabase();
        await Run(database, closure: null);
        await RecordScans(database, pagesOfIon: 3, pagesOfAna: 3);

        var page = new PageKey(Ion, Number: 1);
        var closure = Closure.Upstream(Classification.NewKey(page));
        await Run(database, closure);

        // The jobs of the new pages are not upstream of the first one.
        var pages = await database.ReadCurrent<ScanPage>();
        Assert.Equal(expected: 4, actual: pages.Count);
        Assert.Equal(expected: ["ana.pdf 1", "ion.pdf 1", "ion.pdf 2"], actual: await ReadClassified(database));
    }

    [Fact]
    public async Task ItStartsAtFactsOfSeveralKinds()
    {
        await using var database = await CreateDatabase();
        await database.Record(new Scan("other.pdf", PageCount: 1));
        await database.RunOnce(new ExecuteAllOptions
        {
            Rules = [database.Declarations.Split.RunWith(ThesisJobs.Split, chunkSize: 10)],
            WithoutRules = [database.Declarations.Classify],
        });

        var page = new PageKey(Ion, Number: 2);
        FactKey[] keys =
        [
            Scan.NewKey(Ana),
            ScanPage.NewKey(page),
        ];
        await Run(database, Closure.Downstream(keys));

        Assert.Equal(expected: ["ana.pdf 1", "ion.pdf 2"], actual: await ReadClassified(database));
    }

    [Fact]
    public async Task ItKeepsACopyOfTheKeys()
    {
        await using var database = await CreateDatabase();
        var keys = new List<FactKey<Scan, string>> { Scan.NewKey(Ion) };
        var closure = Closure.Downstream(keys);
        keys[0] = Scan.NewKey(Ana);

        await Run(database, closure);

        Assert.Equal(expected: ["ion.pdf 1", "ion.pdf 2"], actual: await ReadClassified(database));
    }

    [Fact]
    public async Task NothingRunsWithoutAStart()
    {
        await using var database = await CreateDatabase();
        Closure[] empty =
        [
            Closure.Downstream(Scan.NewKey("unknown.pdf")),
            Closure.Upstream(Scan.NewKey("unknown.pdf")),
            Closure.Downstream<FactKey>([]),
            Closure.Upstream<FactKey>([]),
            // No job made it.
            Closure.Upstream(Scan.NewKey(Ion)),
        ];

        foreach (var closure in empty)
        {
            await Run(database, closure);
        }

        Assert.Empty(database.ReadAttempts());
    }

    [Fact]
    public void AKeyMustBeThere()
    {
        Assert.Throws<ArgumentNullException>(static () => Closure.Downstream((IEnumerable<FactKey>) null!));
        Assert.Throws<ArgumentException>(static () => Closure.Downstream<IFactKey>([null!]));
        Assert.Throws<ArgumentException>(static () => Closure.Upstream(default(FactKey)));
        Assert.Throws<ArgumentException>(static () => Closure.Upstream(default(FactKey<Scan>)));
    }

    [Fact]
    public async Task AStaleJobOutsideStillBlocks()
    {
        await using var database = await CreateDatabase();
        await database.RunOnce(new ExecuteAllOptions
        {
            Rules = [database.Declarations.Split.RunWith(ThesisJobs.Split, chunkSize: 10)],
            WithoutRules = [database.Declarations.Classify],
        });
        var page = new PageKey(Ion, Number: 2);
        var closure = Closure.Downstream(ScanPage.NewKey(page));

        var before = await CountClassifyJobs(database, closure);
        Assert.Equal(expected: 1, actual: before.ToRun);
        Assert.Equal(expected: 0, actual: before.Blocked);

        // The PDF must be split again first, but the split is not downstream of a page.
        await RecordScans(database, pagesOfIon: 3, pagesOfAna: 1);
        var after = await CountClassifyJobs(database, closure);
        Assert.Equal(expected: 0, actual: after.ToRun);
        Assert.Equal(expected: 1, actual: after.Blocked);
        await Run(database, closure);
        Assert.Empty(await ReadClassified(database));
    }

    private static async Task<JobCounts> CountClassifyJobs(RuleDatabase<ThesisRules> database, Closure closure)
    {
        await using var run = await database.Partition.StartRun(Ct);
        var options = new FrontierOptions
        {
            Closure = closure,
        };
        await using var frontier = await run.Frontier(database.Declarations.Classify, options, Ct);
        return frontier.RuleProgress.AtStart;
    }

    private static Task Run(RuleDatabase<ThesisRules> database, Closure? closure)
    {
        var rules = database.Declarations;
        return database.RunOnce(new ExecuteAllOptions
        {
            Rules =
            [
                rules.Split.RunWith(ThesisJobs.Split, chunkSize: 10),
                rules.Classify.RunWith(ThesisJobs.Classify, chunkSize: 100),
            ],
            Closure = closure,
        });
    }

    private static async Task<List<string>> ReadClassified(RuleDatabase<ThesisRules> database)
    {
        var classifications = await database.ReadCurrent<Classification>();
        return classifications
            .Select(static classification => $"{classification.Page.Pdf} {classification.Page.Number}")
            .Order(StringComparer.Ordinal)
            .ToList();
    }
}

using System.Globalization;
using System.Text;

namespace FactsLib.Tests;

/// <summary>"Where a fact came from" of chapter 11 of the guide.</summary>
public sealed class LineageTests
{
    private const string Ion = PageOwnerRules.Ion;

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private static FactKey<PageOwner, PageKey> Owner(int page)
    {
        var key = new PageKey(Ion, page);
        return PageOwner.NewKey(key);
    }

    /// <summary>The name on the first page is misread, so the user enters it. Other pages have none.</summary>
    private static async Task<RuleDatabase<PageOwnerRules>> CreateDatabase()
    {
        var database = await PageOwnerRules.CreateDatabase();
        await database.Record(new Scan(Ion, PageCount: 3));
        await database.RunAll();
        await database.EnterName(page: 1, "Ion");
        await database.RunAll();
        return database;
    }

    [Fact]
    public async Task TheGraphHasEverythingThatAFactWasMadeFrom()
    {
        await using var database = await CreateDatabase();
        using var graph = await database.Partition.QueryLineage(Owner(3), Ct);
        Assert.NotNull(graph);

        var student = graph.Start.Fact.As<PageOwner>().Student;
        Assert.Equal(expected: "PageOwner(ion.pdf, 3) is Ion's", actual: $"{graph.Start} is {student}'s");
        var text = new StringBuilder();
        foreach (var job in graph.Jobs)
        {
            text.Append(CultureInfo.InvariantCulture, $"{job}\n");
            foreach (var read in job.Reads)
            {
                text.Append(CultureInfo.InvariantCulture, $"    {read}\n");
            }
        }
        foreach (var fact in graph.Facts.Where(static fact => fact.MadeBy is null))
        {
            var origin = fact.IsManual ? "entered by hand" : "recorded";
            text.Append(CultureInfo.InvariantCulture, $"{fact} was {origin}\n");
        }
        Assert.Equal(
            expected:
            """
            split(ion.pdf)
                Pdf: Scan(ion.pdf)
            classify(ion.pdf, 2)
                Page: ScanPage(ion.pdf, 2)
            classify(ion.pdf, 3)
                Page: ScanPage(ion.pdf, 3)
            attribute(ion.pdf)
                Pdf: Scan(ion.pdf)
                Pages: ScanPage(ion.pdf, 1), ScanPage(ion.pdf, 2), ScanPage(ion.pdf, 3)
                Classifications: Classification(ion.pdf, 1), Classification(ion.pdf, 2), Classification(ion.pdf, 3)
            Scan(ion.pdf) was recorded
            Classification(ion.pdf, 1) was entered by hand

            """,
            actual: text.ToString(),
            ignoreLineEndingDifferences: true);
    }

    [Fact]
    public async Task TheGraphCanBeWalkedFromTheFact()
    {
        await using var database = await CreateDatabase();
        using var graph = await database.Partition.QueryLineage(Owner(3), Ct);
        Assert.NotNull(graph);
        var text = new StringBuilder();

        Walk(graph.Start, seen: [], depth: 0);

        Assert.Equal(
            expected:
            """
            PageOwner(ion.pdf, 3), made by attribute
                Scan(ion.pdf), recorded
                ScanPage(ion.pdf, 1), made by split
                    Scan(ion.pdf), seen above
                ScanPage(ion.pdf, 2), made by split
                    Scan(ion.pdf), seen above
                ScanPage(ion.pdf, 3), made by split
                    Scan(ion.pdf), seen above
                Classification(ion.pdf, 1), entered by hand
                Classification(ion.pdf, 2), made by classify
                    ScanPage(ion.pdf, 2), seen above
                Classification(ion.pdf, 3), made by classify
                    ScanPage(ion.pdf, 3), seen above

            """,
            actual: text.ToString(),
            ignoreLineEndingDifferences: true);

        void Walk(LineageFact fact, HashSet<LineageFact> seen, int depth)
        {
            text.Append(' ', depth * 4);
            if (!seen.Add(fact))
            {
                text.Append(CultureInfo.InvariantCulture, $"{fact}, seen above\n");
                return;
            }
            text.Append(CultureInfo.InvariantCulture, $"{fact}, {OriginOf(fact)}\n");
            foreach (var read in fact.MadeBy?.Reads ?? [])
            {
                foreach (var input in read.Facts)
                {
                    Walk(input, seen, depth + 1);
                }
            }
        }

        static string OriginOf(LineageFact fact)
        {
            if (fact.MadeBy is { } job)
            {
                return $"made by {job.Job.Rule.Name}";
            }
            return fact.IsManual ? "entered by hand" : "recorded";
        }
    }

    [Fact]
    public async Task AJobThatRunsAgainWithTheSameResultIsNotTheMaker()
    {
        await using var database = await CreateDatabase();
        var (rules, year) = (database.Declarations, database.Partition);
        var maker = await FindMaker();
        using (var changes = year.NewChangeSet())
        {
            changes.RequestRerun(rules.Attribute, Scan.NewKey(Ion));
            await changes.Save(Ct);
        }
        await database.RunAll();
        Assert.Equal(expected: maker, actual: await FindMaker());

        await database.EnterName(page: 1, "Ana");
        await database.RunAll();
        Assert.NotEqual(expected: maker, actual: await FindMaker());

        async Task<AttemptId?> FindMaker()
        {
            using var graph = await year.QueryLineage(Owner(3), Ct);
            return graph?.Start.MadeBy?.Attempt;
        }
    }

    [Fact]
    public async Task AFactThatIsRecordedHasNoJobs()
    {
        await using var database = await CreateDatabase();
        var scan = Scan.NewKey(Ion);

        using var graph = await database.Partition.QueryLineage(scan, Ct);

        Assert.NotNull(graph);
        Assert.Empty(graph.Jobs);
        Assert.Same(expected: graph.Start, actual: Assert.Single(graph.Facts));
        Assert.Null(graph.Start.MadeBy);
        Assert.False(graph.Start.IsManual);
    }

    [Fact]
    public async Task ThereIsNoLineageOfAMissingFact()
    {
        await using var database = await CreateDatabase();
        Assert.Null(await database.Partition.QueryLineage(Owner(4), Ct));
    }

    [Fact]
    public async Task TheFactsCannotBeReadAfterTheLineageIsDisposed()
    {
        await using var database = await CreateDatabase();
        var graph = await database.Partition.QueryLineage(Owner(3), Ct);
        Assert.NotNull(graph);
        var owner = graph.Start.Fact.As<PageOwner>();
        graph.Dispose();

        Assert.Throws<ObjectDisposedException>(() => owner.Student.GetValue());
        Assert.Throws<ObjectDisposedException>(() => graph.Jobs[0].ToString());
    }
}

namespace FactsLib.Tests;

/// <summary>Chapter 20 of the guide: rules that use ids instead of generated code.</summary>
public sealed class RuleByHandTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    /// <summary>Kinds and a rule without classes.</summary>
    private sealed class Untyped
    {
        internal Untyped(FactsBuilder facts)
        {
            var page = facts.AddKind("Page");
            Page = page;
            Pdf = page.AddProperty<string>("Pdf", PropertyFlags.Key);
            Number = page.AddProperty<int>("Number", PropertyFlags.Key);

            var classification = facts.AddKind("Classification");
            Classification = classification;
            OfPdf = classification.AddProperty<string>("Pdf", PropertyFlags.Key);
            OfNumber = classification.AddProperty<int>("Number", PropertyFlags.Key);
            Type = classification.AddProperty<DocType>("Type");
            Name = classification.AddOptionalProperty<string>("Name");

            var classify = facts.Rule()
                .Producing(classification)
                .Create("classify", version: 1);
            Classify = classify;
            PageInput = classify.Anchor("Page", page);
        }

        internal FactKind Page { get; }
        internal PropertyId<string> Pdf { get; }
        internal PropertyId<int> Number { get; }
        internal FactKind Classification { get; }
        internal PropertyId<string> OfPdf { get; }
        internal PropertyId<int> OfNumber { get; }
        internal PropertyId<DocType> Type { get; }
        internal OptionalPropertyId<string> Name { get; }
        internal Rule Classify { get; }
        internal InputId PageInput { get; }
    }

    [Fact]
    public async Task ARuleWithoutClassesRuns()
    {
        await using var database = await RuleDatabase<Untyped>.Create(static facts => new Untyped(facts));
        var ids = database.Declarations;
        await RecordPage(database, "ion.pdf");

        await database.RunOnce(ids.Classify.RunWith(
            (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    Accessor page = job.GetInput(ids.PageInput);
                    Fact result = ids.Classification.NewFact();
                    Assert.Throws<ArgumentException>(() => job.Complete(result));
                    result.Set(ids.OfPdf, page.GetAccessor(ids.Pdf));
                    result.Set(ids.OfNumber, page.GetValue(ids.Number));
                    result.Set(ids.Type, DocType.Other);
                    Assert.ThrowsAny<ArgumentException>(() => job.Complete());
                    Assert.ThrowsAny<ArgumentException>(() => job.Complete(result, result));
                    job.Complete(result);
                }
                return Task.CompletedTask;
            },
            chunkSize: 100));

        var rows = await database.Partition.QueryAllCurrent(ids.Classification, Ct)
            .ToListAsync(Ct);
        var row = Assert.Single(rows);
        Assert.Equal(expected: "ion.pdf", actual: row.GetValue(ids.OfPdf));
        Assert.Equal(expected: 1, actual: row.GetValue(ids.OfNumber));
        Assert.Equal(expected: DocType.Other, actual: row.GetValue(ids.Type));
        Assert.Null(row.GetAccessor(ids.Name));
    }

    [Fact]
    public async Task ALoopOverARuleWithoutClasses()
    {
        await using var database = await RuleDatabase<Untyped>.Create(static facts => new Untyped(facts));
        await RecordPage(database, "ion.pdf");

        await using (var run = await database.Partition.StartRun(Ct))
        {
            await using var frontier = await run.Frontier(database.Declarations.Classify, Ct);
            await using var chunk = await frontier.Claim(maxJobs: 5, Ct);
            Assert.NotNull(chunk);
            var job = Assert.Single(chunk.Jobs);
            Assert.Throws<ArgumentException>(() => job.GetInput(default));
            job.Fail("not today");
            await chunk.Finish(Ct);
            Assert.Null(await frontier.Claim(maxJobs: 5, Ct));
        }

        var attempt = Assert.Single(database.ReadAttempts());
        Assert.Equal(expected: "not today", actual: attempt.Message);
        Assert.Null(attempt.Details);
    }

    /// <summary>A fact copies its values as UTF-8, one byte per letter here. A string would need two more.</summary>
    [Fact]
    public async Task CopyingTextFromInputToResultMakesNoString()
    {
        const int length = 4_000_000;
        await using var database = await RuleDatabase<Untyped>.Create(static facts => new Untyped(facts));
        var ids = database.Declarations;
        await RecordPage(database, new string('x', length));
        long allocated = 0;

        await database.RunOnce(ids.Classify.RunWith(
            (chunk, _) =>
            {
                var job = Assert.Single(chunk.Jobs);
                var before = GC.GetAllocatedBytesForCurrentThread();
                var page = job.GetInput(ids.PageInput);
                var result = ids.Classification.NewFact();
                result.Set(ids.OfPdf, page.GetAccessor(ids.Pdf));
                result.Set(ids.Name, page.GetAccessor(ids.Pdf));
                result.Set(ids.OfNumber, page.GetValue(ids.Number));
                result.Set(ids.Type, DocType.Other);
                job.Complete(result);
                allocated = GC.GetAllocatedBytesForCurrentThread() - before;
                return Task.CompletedTask;
            },
            chunkSize: 1));

        const int copies = 2 * length;
        Assert.InRange(allocated, low: copies, high: copies + 100_000);
        var rows = await database.Partition.QueryAllCurrent(ids.Classification, Ct)
            .ToListAsync(Ct);
        var row = Assert.Single(rows);
        string pdf = row.GetValue(ids.OfPdf);
        Assert.Equal(expected: length, actual: pdf.Length);
    }

    private sealed record Mixed(
        Rule<ClassifyInputs, Classification> Classify,
        InputId<ClassifyInputs, ScanPage> Page,
        OptionalPropertyId<Classification, string> Scanner,
        Rule<SplitInputs, ScanInfo> Other,
        InputId<SplitInputs, Scan> OtherInput);

    [Fact]
    public async Task ARuleWithClassesCanUseIdsAndExtraProperties()
    {
        await using var database = await RuleDatabase<Mixed>.Create(
            static facts =>
            {
                facts.Kind<Scan>();
                facts.Kind<ScanPage>();
                facts.Kind<ScanInfo>();
                var scanner = facts.Kind<Classification>()
                    .AddOptionalProperty<string>("Scanner");
                var classify = facts.Rule<ClassifyInputs>()
                    .Producing<Classification>()
                    .Create("classify", version: 1);
                var page = classify.Anchor(i => i.Page);
                var other = facts.Rule<SplitInputs>()
                    .Producing<ScanInfo>()
                    .Create("other", version: 1);
                var otherInput = other.Anchor(i => i.Pdf);
                return new Mixed(classify, page, scanner, other, otherInput);
            });
        var ids = database.Declarations;
        var kind = new FactKind<Classification>(database.Engine.Schema.RequireKindByType(typeof(Classification)));
        var key = new PageKey("ion.pdf", 1);
        await database.Record(new ScanPage(key, "title"));
        await database.Record(new Scan("ion.pdf", PageCount: 1));

        await using (var run = await database.Partition.StartRun(Ct))
        {
            await using var frontier = await run.Frontier(ids.Classify, Ct);
            await using var chunk = await frontier.Claim(maxJobs: 1, Ct);
            Assert.NotNull(chunk);
            var job = Assert.Single(chunk.Jobs);
            var page = job.GetInput(ids.Page);
            Assert.Equal(expected: key, actual: page.Key.GetValue());
            var classification = new Classification(key, DocType.Title, Name: "Ion", Count: 1);
            Fact fact = kind.NewFact(classification)
                .Set(ids.Scanner, "Canon");
            job.Complete(fact);
            await chunk.Finish(Ct);
        }

        var rows = await database.Partition.QueryAllCurrent<Classification>(Ct)
            .ToListAsync(Ct);
        var scanner = Assert.Single(rows)
            .GetAccessor(ids.Scanner);
        Assert.Equal(expected: "Canon", actual: scanner?.GetValue());
    }

    private static async Task RecordPage(RuleDatabase<Untyped> database, string pdf)
    {
        var ids = database.Declarations;
        using var changes = database.Partition.NewChangeSet();
        var page = ids.Page.NewFact()
            .Set(ids.Pdf, pdf)
            .Set(ids.Number, 1);
        changes.Record(page);
        await changes.Save(Ct);
    }
}

namespace FactsLib.Tests;

[FactKind]
public sealed record ScanInfo([FactKey] string Pdf, int PageCount);

[FactKind]
public readonly record struct ScanSize([FactKey] string Pdf, int Size);

public sealed record SplitOutputs(ScanInfo Info, ScanPage[] Pages, Classification? Cover, ScanSize? Size);

public sealed record NoInputs;

public sealed class UnsettableInputs
{
    public Scan? Pdf { get; }
}

/// <summary>Chapter 3 of the guide.</summary>
public sealed class RuleDeclarationTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task ARuleCanOutputSeveralKinds()
    {
        await using var database = await RuleDatabase<Rule<SplitInputs, SplitOutputs>>.Create(
            static facts =>
            {
                facts.Kind<Scan>();
                facts.Kind<ScanInfo>();
                facts.Kind<ScanPage>();
                facts.Kind<Classification>();
                facts.Kind<ScanSize>();
                var rule = facts.Rule<SplitInputs>()
                    .Producing<SplitOutputs>()
                    .Create("split", version: 1);
                rule.Anchor(i => i.Pdf);
                return rule;
            });
        await database.Record(new Scan("ada.pdf", PageCount: 0));
        await database.Record(new Scan("ion.pdf", PageCount: 1));
        var adaInfo = new ScanInfo("ada.pdf", PageCount: 0);
        var ada = new SplitOutputs(adaInfo, Pages: [], Cover: null, Size: null);
        var ionInfo = new ScanInfo("ion.pdf", PageCount: 1);
        var ionPage = new ScanPage(new PageKey("ion.pdf", 1), "text");
        var ionCover = new Classification(ionPage.Key, DocType.Title, Name: "Ion", Count: null);
        var ionSize = new ScanSize("ion.pdf", Size: 5);
        var ion = new SplitOutputs(ionInfo, Pages: [ionPage], Cover: ionCover, Size: ionSize);

        await database.RunOnce(database.Declarations.RunWith(
            (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    Assert.Throws<ArgumentNullException>(() => job.Complete((SplitOutputs) null!));
                    var outputs = job.Inputs.Pdf.Path.GetValue() == "ada.pdf" ? ada : ion;
                    job.Complete(outputs);
                }
                return Task.CompletedTask;
            },
            chunkSize: 10));

        Assert.Equal(expected: 2, actual: (await database.ReadCurrent<ScanInfo>()).Count);
        Assert.Equal(expected: [ionPage], actual: await database.ReadCurrent<ScanPage>());
        Assert.Equal(expected: [ionCover], actual: await database.ReadCurrent<Classification>());
        Assert.Equal(expected: [ionSize], actual: await database.ReadCurrent<ScanSize>());
    }

    [Fact]
    public async Task AnOptionalOutputCanBeAClass()
    {
        await using var database = await RuleDatabase<Rule<SplitInputs, ScanInfo?>>.Create(
            static facts =>
            {
                facts.Kind<Scan>();
                facts.Kind<ScanInfo>();
                var rule = facts.Rule<SplitInputs>()
                    .ProducingOptional<ScanInfo>()
                    .Create("info", version: 1);
                rule.Anchor(i => i.Pdf);
                return rule;
            });
        await database.Record(new Scan("ada.pdf", PageCount: 0));
        await database.Record(new Scan("ion.pdf", PageCount: 1));

        await database.RunOnce(database.Declarations.RunWith(
            static (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    var pdf = job.Inputs.Pdf.GetValue();
                    ScanInfo? output = pdf.PageCount == 0 ? null : new ScanInfo(pdf.Path, pdf.PageCount);
                    job.Complete(output);
                }
                return Task.CompletedTask;
            },
            chunkSize: 10));

        Assert.Equal(expected: [new ScanInfo("ion.pdf", 1)], actual: await database.ReadCurrent<ScanInfo>());
        Assert.All(database.ReadAttempts(), static attempt => Assert.Equal(SavedEnding.Accepted, attempt.Ending));
    }

    [Fact]
    public async Task AnOptionalOutputCanBeAStruct()
    {
        await using var database = await RuleDatabase<Rule<SplitInputs, ScanSize?>>.Create(
            static facts =>
            {
                facts.Kind<Scan>();
                facts.Kind<ScanSize>();
                var rule = facts.Rule<SplitInputs>()
                    .ProducingOptional<ScanSize>()
                    .Create("size", version: 1);
                rule.Anchor(i => i.Pdf);
                return rule;
            });
        await database.Record(new Scan("ada.pdf", PageCount: 0));
        await database.Record(new Scan("ion.pdf", PageCount: 1));

        await database.RunOnce(database.Declarations.RunWith(
            static (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    var pdf = job.Inputs.Pdf.GetValue();
                    ScanSize? output = pdf.PageCount == 0 ? null : new ScanSize(pdf.Path, pdf.PageCount);
                    job.Complete(output);
                }
                return Task.CompletedTask;
            },
            chunkSize: 10));

        Assert.Equal(expected: [new ScanSize("ion.pdf", 1)], actual: await database.ReadCurrent<ScanSize>());
    }

    [Fact]
    public async Task ARuleWithoutAnAnchorHasOneJobForThePartition()
    {
        await using var database = await RuleDatabase<Rule<NoInputs, ScanInfo>>.Create(
            static facts =>
            {
                facts.Kind<ScanInfo>();
                return facts.Rule<NoInputs>()
                    .Producing<ScanInfo>()
                    .Create("total", version: 1);
            });
        var ran = 0;
        var code = database.Declarations.RunWith(
            (chunk, _) =>
            {
                ran++;
                Assert.Single(chunk.Jobs)
                    .Complete(new ScanInfo("all", PageCount: 7));
                return Task.CompletedTask;
            },
            chunkSize: 10);

        await database.RunOnce(code);
        await database.RunOnce(code);

        Assert.Equal(expected: 1, actual: ran);
        Assert.Equal(expected: [new ScanInfo("all", 7)], actual: await database.ReadCurrent<ScanInfo>());
    }

    [Fact]
    public async Task AnInputWithoutASourceIsAnErrorWhenTheEngineOpens()
    {
        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        facts.PartitionKey<Year>();
        facts.Kind<Scan>();
        facts.Kind<ScanPage>();
        facts.Rule<SplitInputs>()
            .ProducingMany<ScanPage>()
            .Create("split", version: 1);

        string path = temp.PathOf("facts.db");
        var connectionString = $"Data Source={path}";
        var error = await Assert.ThrowsAsync<InvalidOperationException>(() => facts.Open(connectionString, Ct));
        Assert.Equal(
            expected: "Input 'Pdf' of rule 'split' has no source. Declare it as the anchor of the rule.",
            actual: error.Message);
    }

    [Fact]
    public async Task ACycleIsAnErrorWhenTheEngineOpens()
    {
        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        facts.PartitionKey<Year>();
        facts.Kind<Scan>();
        var rule = facts.Rule<SplitInputs>()
            .Producing<Scan>()
            .Create("copy", version: 1);
        rule.Anchor(i => i.Pdf);

        string path = temp.PathOf("facts.db");
        var connectionString = $"Data Source={path}";
        var error = await Assert.ThrowsAsync<ArgumentException>(() => facts.Open(connectionString, Ct));
        Assert.Contains("a fact kind depends on itself", error.Message, StringComparison.Ordinal);
    }

    [Fact]
    public void WrongDeclarationsAreRefusedAtOnce()
    {
        var facts = new FactsBuilder();
        facts.Kind<Scan>();
        facts.Kind<ScanPage>();

        var builder = facts.Rule<SplitInputs>();
        Assert.Throws<InvalidOperationException>(() => builder.Producing<ScanInfo>());
        Assert.Throws<InvalidOperationException>(() => builder.Producing<PageKey>());
        Assert.Throws<ArgumentException>(() => builder.ProducingOptional<ScanSize>(default(ScanSize)));

        var unsettable = facts.Rule<UnsettableInputs>()
            .ProducingMany<ScanPage>();
        var error = Assert.Throws<InvalidOperationException>(() => unsettable.Create("unsettable", version: 1));
        Assert.StartsWith("Member 'Pdf' of", error.Message, StringComparison.Ordinal);

        var pages = builder.ProducingMany<ScanPage>();
        Assert.Throws<ArgumentOutOfRangeException>(() => pages.Create("split", version: 0));
        var builtRule = pages.Create("split", version: 1);
        Rule<SplitInputs, ScanPage[]> rule = builtRule;
        Assert.Same(expected: rule, actual: (Rule<SplitInputs, ScanPage[]>) builtRule);
        var notAMember = new Scan("x", PageCount: 1);
        Assert.Throws<ArgumentException>(AnchorNotAMember);
        AnchorPdf();
        Assert.Throws<InvalidOperationException>(AnchorPdf);
        Assert.ThrowsAny<Exception>(() => pages.Create("split", version: 1));
        Assert.Throws<ArgumentOutOfRangeException>(() => rule.RunWith(ThesisJobs.Split, chunkSize: 0));

        void AnchorNotAMember() => builtRule.Anchor(i => notAMember);
        void AnchorPdf() => builtRule.Anchor(i => i.Pdf);
    }

    [Fact]
    public void BuilderWithoutClasses_ConvertsToTheSameRule()
    {
        var facts = new FactsBuilder();
        FactKind page = facts.AddKind("Page");
        var builder = facts.Rule()
            .Producing(page)
            .Create("classify", version: 1);
        Rule rule = builder;
        Assert.Same(expected: rule, actual: (Rule) builder);
    }

    [Fact]
    public void ConvertingANullBuilder_IsRefused()
    {
        Assert.Throws<ArgumentNullException>(() => (FactKind) default(FactKindBuilder)!);
        Assert.Throws<ArgumentNullException>(() => (FactKind) default(FactKindBuilder<Scan>)!);
        Assert.Throws<ArgumentNullException>(() => (FactKind<Scan>) default(FactKindBuilder<Scan>)!);
        Assert.Throws<ArgumentNullException>(() => (PartitionKey) default(PartitionKeyBuilder)!);
        Assert.Throws<ArgumentNullException>(() => (Rule) default(RuleBuilder)!);
        Assert.Throws<ArgumentNullException>(() => (InputId) default(AnchorBuilder)!);
    }

    [Fact]
    public async Task TwoJobsCannotOutputTheSameKey()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var rules = database.Declarations;
        await database.Record(new Scan("ada.pdf", PageCount: 1));
        await database.Record(new Scan("ion.pdf", PageCount: 1));

        await database.RunOnce(
            rules.Split.RunWith(
                static (chunk, _) =>
                {
                    foreach (var job in chunk.Jobs)
                    {
                        job.Complete([new ScanPage(new PageKey("shared.pdf", 1), job.Inputs.Pdf.Path.GetValue())]);
                    }
                    return Task.CompletedTask;
                },
                chunkSize: 10),
            rules.Classify.RunWith(ThesisJobs.Classify, chunkSize: 10));

        var page = Assert.Single(await database.ReadCurrent<ScanPage>());
        Assert.Equal(expected: "ada.pdf", actual: page.Text);
        var second = database.ReadAttempts()[1];
        Assert.Equal(expected: SavedEnding.Failed, actual: second.Ending);
        Assert.Equal(expected: SavedFailure.KeyTaken, actual: second.Failure);
    }
}

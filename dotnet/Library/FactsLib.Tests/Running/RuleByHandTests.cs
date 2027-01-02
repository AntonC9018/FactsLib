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
        await RecordPage(database.Declarations, database.Partition, "ion.pdf");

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

        await using var rows = database.Partition.QueryAllCurrent(ids.Classification, Ct);
        var row = await rows.SingleAsync(Ct);
        Assert.Equal(expected: "ion.pdf", actual: row.GetValue(ids.OfPdf));
        Assert.Equal(expected: 1, actual: row.GetValue(ids.OfNumber));
        Assert.Equal(expected: DocType.Other, actual: row.GetValue(ids.Type));
        Assert.Null(row.GetAccessor(ids.Name));
    }

    [Fact]
    public async Task ALoopOverARuleWithoutClasses()
    {
        await using var database = await RuleDatabase<Untyped>.Create(static facts => new Untyped(facts));
        await RecordPage(database.Declarations, database.Partition, "ion.pdf");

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

    /// <summary>A rule without classes that finds the last classified page of a type, and maybe its page.</summary>
    private sealed class UntypedLookups
    {
        internal UntypedLookups(FactsBuilder facts)
        {
            Ids = new Untyped(facts);
            var result = facts.AddKind("Last");
            result.AddProperty<int>("Number", PropertyFlags.Key);
            var last = facts.Rule()
                .Producing(result)
                .Create("last", version: 1);
            Last = last;
            Page = last.Anchor("Page", Ids.Page);
            Title = last.Lookup("Title", Ids.Classification)
                .Where(Page, [(Ids.OfPdf, Ids.Pdf)])
                .Where(Ids.Type.EqualTo(DocType.Title) & Ids.Name.EqualTo("ion"))
                .PickMinBy(Ids.Type)
                .ThenMaxBy(Ids.OfNumber)
                .InvalidatedWhenAnyOfTheseChange(Ids.Name);
            Other = last.LookupOptional("Other", Ids.Page)
                .Where(Title, [(Ids.Number, Ids.OfNumber)])
                .Where(Ids.Pdf.EqualTo("other.pdf"));
        }

        internal Untyped Ids { get; }
        internal Rule Last { get; }
        internal InputId Page { get; }
        internal InputId Title { get; }
        internal InputId Other { get; }
    }

    [Fact]
    public async Task ARuleWithoutClassesLooksUpFacts()
    {
        await using var database = await RuleDatabase<UntypedLookups>.Create(static facts => new UntypedLookups(facts));
        var rule = database.Declarations;
        await RecordPage(rule.Ids, database.Partition, "ion.pdf");
        await RecordClassification(number: 2, DocType.Title, name: "ion");
        await RecordClassification(number: 3, DocType.Title, name: "ion");
        await RecordClassification(number: 4, DocType.Other, name: "ion");
        await RecordClassification(number: 5, DocType.Title, name: "ana");

        await using var run = await database.Partition.StartRun(Ct);
        await using var frontier = await run.Frontier(rule.Last, Ct);
        await using var chunk = await frontier.Claim(maxJobs: 5, Ct);
        Assert.NotNull(chunk);
        var job = Assert.Single(chunk.Jobs);
        var title = job.GetInput(rule.Title);
        Assert.Equal(expected: 3, actual: title.GetValue(rule.Ids.OfNumber));
        var hasTitle = job.TryGetInput(rule.Title, out _);
        Assert.True(hasTitle);
        var hasOther = job.TryGetInput(rule.Other, out _);
        Assert.False(hasOther);
        Assert.Throws<InvalidOperationException>(() => job.GetInput(rule.Other));

        async Task RecordClassification(int number, DocType type, string name)
        {
            var ids = rule.Ids;
            var fact = ids.Classification.NewFact();
            fact.Set(ids.OfPdf, "ion.pdf");
            fact.Set(ids.OfNumber, number);
            fact.Set(ids.Type, type);
            fact.Set(ids.Name, name);
            using var changes = database.Partition.NewChangeSet();
            changes.AddManualEntry(fact);
            await changes.Save(Ct);
        }
    }

    /// <summary>The rule of chapter 7 without classes, with a set that differs from what it searches with.</summary>
    private sealed class UntypedSets
    {
        internal UntypedSets(FactsBuilder facts)
        {
            Ids = new Untyped(facts);
            var pdf = facts.AddKind("Pdf");
            Pdf = pdf;
            Path = pdf.AddProperty<string>("Path", PropertyFlags.Key);
            var result = facts.AddKind("Count");
            result.AddProperty<int>("Number", PropertyFlags.Key);
            var attribute = facts.Rule()
                .Producing(result)
                .Create("attribute", version: 1);
            Attribute = attribute;
            var pdfInput = attribute.Anchor("Pdf", pdf);
            Pages = attribute.LookupSet("Pages", Ids.Page)
                .Where(pdfInput, [(Ids.Pdf, Path)])
                .InvalidatedWhenAnyOfTheseChange(Ids.Pdf, Ids.Number)
                .BlockedIfEmpty();
            Classifications = attribute.LookupSet("Classifications", Ids.Classification)
                .Where(Ids.Name.IsMissing() & !Ids.Type.EqualTo(DocType.Title))
                .Match(
                    Pages,
                    [(Ids.OfPdf, Ids.Pdf), (Ids.OfNumber, Ids.Number)],
                    match => match.BlockedIfUnmatched())
                .InvalidatedOnlyByExistence();
            OfOtherPages = attribute.LookupSet("OfOtherPages", Ids.Classification)
                .Where(pdfInput, [(Ids.OfPdf, Comparison.Equal, Path)])
                .Match(Pages, [(Ids.OfNumber, Comparison.NotEqual, Ids.Number)]);
        }

        internal Untyped Ids { get; }
        internal FactKind Pdf { get; }
        internal PropertyId<string> Path { get; }
        internal Rule Attribute { get; }
        internal InputSetId Pages { get; }
        internal InputSetId Classifications { get; }
        internal InputSetId OfOtherPages { get; }
    }

    [Fact]
    public async Task ARuleWithoutClassesReadsSets()
    {
        await using var database = await RuleDatabase<UntypedSets>.Create(static facts => new UntypedSets(facts));
        var rule = database.Declarations;
        var ids = rule.Ids;
        using (var changes = database.Partition.NewChangeSet())
        {
            var pdf = rule.Pdf.NewFact()
                .Set(rule.Path, "ion.pdf");
            changes.Record(pdf);
            await changes.Save(Ct);
        }
        await RecordPage(ids, database.Partition, "ion.pdf");
        await RecordClassification(number: 1, DocType.Title);
        Assert.False(await CanClaim());
        await RecordClassification(number: 1, DocType.Other);
        await RecordClassification(number: 2, DocType.Title);

        await using var run = await database.Partition.StartRun(Ct);
        await using var frontier = await run.Frontier(rule.Attribute, Ct);
        await using var chunk = await frontier.Claim(maxJobs: 5, Ct);
        Assert.NotNull(chunk);
        var job = Assert.Single(chunk.Jobs);
        Accessor page = Assert.Single(job.GetInputSet(rule.Pages));
        Assert.Equal(expected: 1, actual: page.GetValue(ids.Number));
        var classifications = job.GetInputSet(rule.Classifications)
            .SortedBy(found => found.GetValue(ids.OfNumber));
        var classification = Assert.Single(classifications);
        Assert.Equal(expected: DocType.Other, actual: classification.GetValue(ids.Type));
        var other = Assert.Single(job.GetInputSet(rule.OfOtherPages));
        Assert.Equal(expected: 2, actual: other.GetValue(ids.OfNumber));
        Assert.Throws<ArgumentException>(() => job.GetInputSet(default));
        Assert.Equal(expected: "Pages", actual: rule.Pages.Name);

        async Task<bool> CanClaim()
        {
            await using var early = await database.Partition.StartRun(Ct);
            await using var frontierNow = await early.Frontier(rule.Attribute, Ct);
            await using var claimed = await frontierNow.Claim(maxJobs: 5, Ct);
            return claimed is not null;
        }

        async Task RecordClassification(int number, DocType type)
        {
            var fact = ids.Classification.NewFact()
                .Set(ids.OfPdf, "ion.pdf")
                .Set(ids.OfNumber, number)
                .Set(ids.Type, type);
            using var changes = database.Partition.NewChangeSet();
            changes.AddManualEntry(fact);
            await changes.Save(Ct);
        }
    }

    [Fact]
    public void MatchesThatASetCannotSearchWithAreRefused()
    {
        var facts = new FactsBuilder();
        var ids = new Untyped(facts);
        var rule = facts.Rule()
            .Producing(ids.Classification)
            .Create("last", version: 1);
        rule.Anchor("Page", ids.Page);
        InputSetId pages = rule.LookupSet("Pages", ids.Page);
        var lookup = rule.LookupSet("Classifications", ids.Classification);
        InputSetId self = lookup;

        Assert.Throws<ArgumentException>(() => lookup.Match(pages, equalities: []));
        Assert.Throws<ArgumentException>(() => lookup.Match(pages, [(ids.OfPdf, ids.Number)]));
        Assert.Throws<ArgumentException>(() => lookup.Match(self, [(ids.OfPdf, ids.OfPdf)]));
        Assert.Throws<ArgumentException>(() => lookup.Match(default, [(ids.OfPdf, ids.Pdf)]));
        const Comparison unknown = (Comparison) 2;
        Assert.Throws<ArgumentOutOfRangeException>(() => lookup.Match(pages, [(ids.OfPdf, unknown, ids.Pdf)]));
        Assert.Throws<InvalidOperationException>(() => rule.LookupSet("Pages", ids.Page));
    }

    [Fact]
    public async Task AnOptionalLookupWithoutClassesCanBlock()
    {
        await using var database = await RuleDatabase<BlockingLookup>.Create(static facts => new BlockingLookup(facts));
        var ids = database.Declarations;
        await RecordPage(ids.Ids, database.Partition, "ion.pdf");
        await using var run = await database.Partition.StartRun(Ct);
        await using var frontier = await run.Frontier(ids.Rule, Ct);
        Assert.Null(await frontier.Claim(maxJobs: 1, Ct));
    }

    private sealed class BlockingLookup
    {
        internal BlockingLookup(FactsBuilder facts)
        {
            Ids = new Untyped(facts);
            var result = facts.AddKind("Result");
            result.AddProperty<int>("Number", PropertyFlags.Key);
            var rule = facts.Rule()
                .Producing(result)
                .Create("wait", version: 1);
            rule.Anchor("Page", Ids.Page);
            rule.LookupOptional("Classification", Ids.Classification)
                .BlockedIfMissing();
            Rule = rule;
        }

        internal Untyped Ids { get; }
        internal Rule Rule { get; }
    }

    /// <summary>A rule whose one lookup waits while another classification can still appear.</summary>
    private sealed class WaitingLookup
    {
        internal WaitingLookup(FactsBuilder facts, bool findsSet)
        {
            Ids = new Untyped(facts);
            var result = facts.AddKind("Result");
            result.AddProperty<int>("Number", PropertyFlags.Key);
            var rule = facts.Rule()
                .Producing(result)
                .Create("wait", version: 1);
            rule.Anchor("Page", Ids.Page);
            if (findsSet)
            {
                rule.LookupSet("Classifications", Ids.Classification)
                    .BlockedBy(BlockingJobs.CanAddFacts);
            }
            else
            {
                rule.LookupOptional("Classification", Ids.Classification)
                    .BlockedBy(BlockingJobs.CanAddFacts);
            }
            Rule = rule;
        }

        internal Untyped Ids { get; }
        internal Rule Rule { get; }
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task ALookupWithoutClassesWaitsForJobsThatCanAddFacts(bool findsSet)
    {
        await using var database = await RuleDatabase<WaitingLookup>.Create(
            facts => new WaitingLookup(facts, findsSet));
        var rules = database.Declarations;
        await RecordPage(rules.Ids, database.Partition, "ion.pdf");
        Assert.False(await CanRun());

        // The job that could add a classification runs, and adds none.
        await database.RunOnce(new ExecuteAllOptions
        {
            Rules =
            [
                rules.Ids.Classify.RunWith(
                    static (chunk, _) =>
                    {
                        chunk.Jobs[0].Fail("The page is unreadable.");
                        return Task.CompletedTask;
                    },
                    chunkSize: 1),
            ],
            WithoutRules = [rules.Rule],
        });
        Assert.True(await CanRun());

        async Task<bool> CanRun()
        {
            await using var run = await database.Partition.StartRun(Ct);
            await using var frontier = await run.Frontier(rules.Rule, Ct);
            return frontier.RuleProgress.AtStart.ToRun == 1;
        }
    }

    [Fact]
    public void ConditionsThatALookupCannotSearchWithAreRefused()
    {
        var facts = new FactsBuilder();
        var ids = new Untyped(facts);
        var rule = facts.Rule()
            .Producing(ids.Classification)
            .Create("last", version: 1);
        InputId page = rule.Anchor("Page", ids.Page);
        var lookup = rule.Lookup("Title", ids.Classification);
        InputId self = lookup;

        var either = ids.Type.EqualTo(DocType.Title) | ids.Type.EqualTo(DocType.Other);
        Assert.Throws<ArgumentException>(() => lookup.Where(either));
        Assert.Throws<ArgumentException>(() => lookup.Where(!either));
        Assert.Throws<ArgumentException>(() => lookup.Where(!(ids.Name.IsMissing() & ids.Name.EqualTo("ion"))));
        Assert.Throws<ArgumentException>(() => lookup.Where(ids.Pdf.EqualTo("ion.pdf")));
        Assert.Throws<ArgumentException>(() => lookup.Where(page, [(ids.OfPdf, ids.Number)]));
        Assert.Throws<ArgumentException>(() => lookup.Where(page, [(ids.OfPdf, ids.OfPdf)]));
        Assert.Throws<ArgumentException>(() => lookup.Where(self, [(ids.OfPdf, ids.OfPdf)]));
        Assert.Throws<ArgumentException>(() => lookup.Where(default, [(ids.OfPdf, ids.Pdf)]));
        Assert.Throws<ArgumentException>(() => lookup.Where(page, equalities: []));
        const Comparison unknown = (Comparison) 2;
        Assert.Throws<ArgumentOutOfRangeException>(() => lookup.Where(page, [(ids.OfPdf, unknown, ids.Pdf)]));
        Assert.Throws<ArgumentException>(() => lookup.PickMaxBy(ids.Number));
        Assert.Throws<InvalidOperationException>(() => lookup.ThenMinBy(ids.OfNumber));
    }

    /// <summary>A fact copies its values as UTF-8, one byte per letter here. A string would need two more.</summary>
    [Fact]
    public async Task CopyingTextFromInputToResultMakesNoString()
    {
        const int length = 4_000_000;
        await using var database = await RuleDatabase<Untyped>.Create(static facts => new Untyped(facts));
        var ids = database.Declarations;
        await RecordPage(database.Declarations, database.Partition, new string('x', length));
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
        await using var rows = database.Partition.QueryAllCurrent(ids.Classification, Ct);
        var row = await rows.SingleAsync(Ct);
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

        await using var rows = database.Partition.QueryAllCurrent<Classification>(Ct);
        var row = await rows.SingleAsync(Ct);
        var scanner = row.GetAccessor(ids.Scanner);
        Assert.Equal(expected: "Canon", actual: scanner?.GetValue());
    }

    private static async Task RecordPage(Untyped ids, Partition partition, string pdf)
    {
        using var changes = partition.NewChangeSet();
        var page = ids.Page.NewFact()
            .Set(ids.Pdf, pdf)
            .Set(ids.Number, 1);
        changes.Record(page);
        await changes.Save(Ct);
    }
}

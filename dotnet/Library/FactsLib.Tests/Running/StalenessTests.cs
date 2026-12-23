namespace FactsLib.Tests;

public sealed record TitleInputs(Classification Classification);

/// <summary>Chapter 5 of the guide.</summary>
public sealed class StalenessTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private static async Task<RuleDatabase<Rule<TitleInputs, ScanInfo>>> CreateDatabase(
        Action<AnchorBuilder<TitleInputs, Classification>> declare)
    {
        return await RuleDatabase<Rule<TitleInputs, ScanInfo>>.Create(
            facts =>
            {
                facts.Kind<Classification>();
                facts.Kind<ScanInfo>();
                var rule = facts.Rule<TitleInputs>()
                    .Producing<ScanInfo>()
                    .Create("title", version: 1);
                declare(rule.Anchor(i => i.Classification));
                return rule;
            });
    }

    private static Classification NewClassification(
        string? name = "Ion",
        int? count = 1,
        DocType type = DocType.Title,
        string pdf = "ion.pdf") => new(new PageKey(pdf, 1), type, Name: name, Count: count);

    /// <summary>Records the classification, runs the rule and returns how many jobs it had.</summary>
    private static async Task<int> CountJobs(
        RuleDatabase<Rule<TitleInputs, ScanInfo>> database,
        Classification classification)
    {
        await database.Record(classification);
        var before = database.ReadAttempts().Count;
        await database.RunOnce(database.Declarations.RunWith(
            static (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    var pdf = job.Inputs.Classification.Page.Pdf.GetValue();
                    job.Complete(new ScanInfo(pdf, PageCount: 1));
                }
                return Task.CompletedTask;
            },
            chunkSize: 10));
        return database.ReadAttempts().Count - before;
    }

    [Fact]
    public async Task AJobRunsAgainOnlyWhenAPropertyItDependsOnChanges()
    {
        await using var database = await CreateDatabase(
            static anchor => anchor.InvalidatedWhenAnyOfTheseChange(c => new { c.Type, c.Name }));
        Assert.Equal(expected: 1, actual: await CountJobs(database, NewClassification()));
        Assert.Equal(expected: 0, actual: await CountJobs(database, NewClassification(count: 2)));
        Assert.Equal(expected: 0, actual: await CountJobs(database, NewClassification(count: null)));
        Assert.Equal(expected: 1, actual: await CountJobs(database, NewClassification(name: null)));
        Assert.Equal(expected: 1, actual: await CountJobs(database, NewClassification(type: DocType.Other)));
    }

    [Fact]
    public async Task WithoutADeclarationAnyChangeCounts()
    {
        await using var database = await CreateDatabase(static _ => { });
        Assert.Equal(expected: 1, actual: await CountJobs(database, NewClassification()));
        Assert.Equal(expected: 1, actual: await CountJobs(database, NewClassification(count: 2)));
        Assert.Equal(expected: 0, actual: await CountJobs(database, NewClassification(count: 2)));
    }

    [Fact]
    public async Task AJobCanDependOnlyOnTheExistenceOfItsFact()
    {
        await using var byExistence = await CreateDatabase(static anchor => anchor.InvalidatedOnlyByExistence());
        await using var byKey = await CreateDatabase(
            static anchor => anchor.InvalidatedWhenAnyOfTheseChange(c => c.Page));
        foreach (var database in new[] { byExistence, byKey })
        {
            Assert.Equal(expected: 1, actual: await CountJobs(database, NewClassification()));
            Assert.Equal(expected: 0, actual: await CountJobs(database, NewClassification(name: "Ada")));
            Assert.Equal(expected: 1, actual: await CountJobs(database, NewClassification(pdf: "ada.pdf")));
        }
    }

    [Fact]
    public async Task AMemberWithSeveralPropertiesStandsForAllOfThem()
    {
        await using var database = await CreateDatabase(
            static anchor => anchor.InvalidatedWhenAnyOfTheseChange(c => new { c.Page, c.Count }));
        var input = Assert.Single(database.Declarations.Schema.Inputs);
        var names = input.InvalidatingProperties!.Select(static property => property.Name);
        Assert.Equal(expected: ["Page.Pdf", "Page.Number", "Count"], actual: names);
    }

    [Fact]
    public async Task WrongPropertiesAreRefusedWhenTheEngineOpens()
    {
        var error = await OpenWrongly(static anchor => anchor.InvalidatedWhenAnyOfTheseChange(c => c.Name!.Length));
        Assert.Contains("'c.Name.Length' is not a property of", error.Message, StringComparison.Ordinal);
        Assert.Contains("input 'Classification' of rule 'title'", error.Message, StringComparison.Ordinal);
        error = await OpenWrongly(static anchor => anchor.InvalidatedWhenAnyOfTheseChange(c => c.Count.HasValue));
        Assert.Contains("'c.Count.HasValue' is not a property of", error.Message, StringComparison.Ordinal);
        error = await OpenWrongly(static anchor => anchor.InvalidatedWhenAnyOfTheseChange(c => c));
        Assert.Contains("'c' is not a property of", error.Message, StringComparison.Ordinal);
        error = await OpenWrongly(static anchor => anchor.InvalidatedWhenAnyOfTheseChange(c => new { }));
        Assert.Contains("no property is named", error.Message, StringComparison.Ordinal);
        error = await OpenWrongly(
            static anchor => anchor.InvalidatedWhenAnyOfTheseChange(c => new { c.Page, c.Page.Pdf }));
        Assert.Contains("'Page.Pdf' is given twice", error.Message, StringComparison.Ordinal);
    }

    private static Task<Exception> OpenWrongly(Action<AnchorBuilder<TitleInputs, Classification>> declare)
    {
        return Assert.ThrowsAnyAsync<Exception>(Open);

        Task Open() => CreateDatabase(declare);
    }

    [Fact]
    public async Task WhatInvalidatesAnInputIsDeclaredOnce()
    {
        await using var database = await CreateDatabase(
            static anchor =>
            {
                anchor.InvalidatedOnlyByExistence();
                Assert.Throws<InvalidOperationException>(anchor.InvalidatedOnlyByExistence);
                Assert.Throws<InvalidOperationException>(DeclareName);

                void DeclareName() => anchor.InvalidatedWhenAnyOfTheseChange(c => c.Name);
            });
    }

    [Fact]
    public void ARuleWithoutClassesNamesPropertiesById()
    {
        var facts = new FactsBuilder();
        var page = facts.AddKind("Page");
        var number = page.AddProperty<int>("Number", PropertyFlags.Key);
        var text = page.AddOptionalProperty<string>("Text");
        var other = facts.AddKind("Other");
        var id = other.AddProperty<int>("Id", PropertyFlags.Key);
        var anchor = facts.Rule()
            .Producing(other)
            .Create("rule", version: 1)
            .Anchor("Page", page);

        Assert.Throws<ArgumentException>(() => anchor.InvalidatedWhenAnyOfTheseChange());
        Assert.Throws<ArgumentException>(() => anchor.InvalidatedWhenAnyOfTheseChange(id));
        Assert.Throws<ArgumentException>(() => anchor.InvalidatedWhenAnyOfTheseChange(default(PropertyId)));
        Assert.Same(expected: anchor, actual: anchor.InvalidatedWhenAnyOfTheseChange(number, text));
        Assert.Throws<InvalidOperationException>(anchor.InvalidatedOnlyByExistence);
    }

    private sealed record Untyped(
        Rule Rule,
        FactKind Page,
        PropertyId<int> Number,
        OptionalPropertyId<string> Text,
        OptionalPropertyId<string> Note,
        FactKind Other,
        PropertyId<int> Id);

    private static Task<RuleDatabase<Untyped>> CreateUntyped(Action<AnchorBuilder, Untyped> declare)
    {
        return RuleDatabase<Untyped>.Create(
            facts =>
            {
                var page = facts.AddKind("Page");
                var number = page.AddProperty<int>("Number", PropertyFlags.Key);
                var text = page.AddOptionalProperty<string>("Text");
                var note = page.AddOptionalProperty<string>("Note");
                var other = facts.AddKind("Other");
                var id = other.AddProperty<int>("Id", PropertyFlags.Key);
                var rule = facts.Rule()
                    .Producing(other)
                    .Create("rule", version: 1);
                var ids = new Untyped(rule, page, number, Text: text, Note: note, other, id);
                declare(rule.Anchor("Page", page), ids);
                return ids;
            });
    }

    [Fact]
    public async Task ARuleWithoutClassesRunsAgainOnlyWhenWhatItDependsOnChanges()
    {
        await using var byText = await CreateUntyped(
            static (anchor, ids) => anchor.InvalidatedWhenAnyOfTheseChange(ids.Number, ids.Text));
        Assert.Equal(expected: [1, 0, 1], actual: await CountUntypedJobs(byText));
        await using var byExistence = await CreateUntyped(
            static (anchor, _) => anchor.InvalidatedOnlyByExistence());
        Assert.Equal(expected: [1, 0, 0], actual: await CountUntypedJobs(byExistence));

        var error = await Assert.ThrowsAnyAsync<Exception>(OpenWithTextTwice);
        Assert.Contains("'Text' is given twice", error.Message, StringComparison.Ordinal);

        static Task OpenWithTextTwice()
        {
            return CreateUntyped(
                static (anchor, ids) => anchor.InvalidatedWhenAnyOfTheseChange(ids.Text, ids.Text));
        }
    }

    private readonly record struct PageContent(string Text, string Note);

    /// <summary>Records a page, changes its note and then its text, and counts the jobs after each.</summary>
    private static async Task<int[]> CountUntypedJobs(RuleDatabase<Untyped> database)
    {
        var ids = database.Declarations;
        PageContent[] contents =
        [
            new(Text: "old", Note: "old"),
            new(Text: "old", Note: "new"),
            new(Text: "new", Note: "new"),
        ];
        var counts = new int[contents.Length];
        for (var i = 0; i < contents.Length; i++)
        {
            using var changes = database.Partition.NewChangeSet();
            var page = ids.Page.NewFact()
                .Set(ids.Number, 1)
                .Set(ids.Text, contents[i].Text)
                .Set(ids.Note, contents[i].Note);
            changes.Record(page);
            await changes.Save(Ct);

            var before = database.ReadAttempts().Count;
            await database.RunOnce(ids.Rule.RunWith(
                (chunk, _) =>
                {
                    foreach (var job in chunk.Jobs)
                    {
                        var result = ids.Other.NewFact()
                            .Set(ids.Id, 1);
                        job.Complete(result);
                    }
                    return Task.CompletedTask;
                },
                chunkSize: 1));
            counts[i] = database.ReadAttempts().Count - before;
        }
        return counts;
    }

    /// <summary>A kind declared by hand can get its properties after the rule.</summary>
    [Fact]
    public async Task PropertiesCanBeDeclaredAfterTheRule()
    {
        OptionalPropertyId<ByHandScan, string> scanner = default;
        await using var database = await RuleDatabase<Rule<ByHandInputs, ScanInfo>>.Create(
            facts =>
            {
                facts.Kind<ScanInfo>();
                var scan = facts.AddKind<ByHandScan>("Scan");
                var rule = facts.Rule<ByHandInputs>()
                    .Producing<ScanInfo>()
                    .Create("info", version: 1);
                rule.Anchor(i => i.Scan)
                    .InvalidatedWhenAnyOfTheseChange(
                        s => new { s.PageCount, s.Size!.Value.Width, Scanner = Facts.GetValue(s, scanner) });
                scan.AddProperty<string>("Path", PropertyFlags.Key);
                scan.AddProperty<int>("PageCount");
                scan.AddOptionalProperty<int>("Size.Width");
                scan.AddOptionalProperty<int>("Size.Height");
                scanner = scan.AddOptionalProperty<string>("Scanner");
                return rule;
            });
        var input = Assert.Single(database.Declarations.Schema.Inputs);
        var names = input.InvalidatingProperties!.Select(static property => property.Name);
        Assert.Equal(expected: ["PageCount", "Size.Width", "Scanner"], actual: names);
    }
}

public readonly record struct PaperSize(int Width, int Height);

public sealed record ByHandScan(string Path, int PageCount, PaperSize? Size);

public sealed record ByHandInputs(ByHandScan Scan);

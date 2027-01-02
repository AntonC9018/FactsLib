namespace FactsLib.Tests;

/// <summary>Chapter 12 of the guide, apart from running jobs again.</summary>
public sealed class ManualEntryTests
{
    private static readonly PageKey First = new("ion.pdf", 1);
    private static readonly PageKey Second = new("ion.pdf", 2);
    private static readonly PageKey Unknown = new("lost.pdf", 1);

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    /// <summary>Has two pages with classifications.</summary>
    private static async Task<RuleDatabase<ThesisRules>> CreateDatabase()
    {
        var database = await ThesisRules.CreateDatabase();
        await database.Record(new Scan("ion.pdf", PageCount: 2));
        await database.RunBoth();
        return database;
    }

    private static async Task<ChangeCounts> Save(RuleDatabase<ThesisRules> database, Action<ChangeSet> change)
    {
        using var changes = database.Partition.NewChangeSet();
        change(changes);
        return await changes.Save(Ct);
    }

    private static async Task<Classification?> ReadClassification(RuleDatabase<ThesisRules> database, PageKey page)
    {
        var all = await database.ReadCurrent<Classification>();
        return all.SingleOrDefault(classification => classification.Page == page);
    }

    private static Classification Typed(PageKey page, string name = "Ion") =>
        new(page, DocType.Title, name, Count: null);

    [Fact]
    public async Task AnEntryCountsUntilItIsWithdrawn()
    {
        await using var database = await CreateDatabase();
        var year = database.Partition;
        var output = await ReadClassification(database, First);
        var entered = new Classification(First, DocType.Title, "Ion", Count: null);

        using (var changes = year.NewChangeSet())
        {
            changes.AddManualEntry(entered, note: "typo");
            var counts = await changes.Save(Ct);
            Assert.Equal(expected: Counts.Of(manualEntries: 1), actual: counts);
        }
        Assert.Equal(expected: entered, actual: await ReadClassification(database, First));

        using (var changes = year.NewChangeSet())
        {
            changes.WithdrawManualEntry(Classification.NewKey(First));
            var counts = await changes.Save(Ct);
            Assert.Equal(expected: Counts.Of(withdrawnEntries: 1), actual: counts);
        }
        Assert.Equal(expected: output, actual: await ReadClassification(database, First));
    }

    [Fact]
    public async Task RetractingADerivedFactIsAnEntryToo()
    {
        await using var database = await CreateDatabase();
        var key = Classification.NewKey(First);

        var counts = await Save(database, changes => changes.Retract(key, note: "junk"));

        Assert.Equal(expected: Counts.Of(manualEntries: 1), actual: counts);
        Assert.Null(await ReadClassification(database, First));
        // The result of a job does not bring it back.
        var classify = database.Declarations.Classify;
        await Save(database, changes => changes.RequestRerun(classify, ScanPage.NewKey(First)));
        await database.RunBoth();
        Assert.Null(await ReadClassification(database, First));

        await Save(database, changes => changes.WithdrawManualEntry(key));
        Assert.NotNull(await ReadClassification(database, First));
    }

    [Fact]
    public async Task AnEntryCanBeForAFactThatNoJobOutputs()
    {
        await using var database = await CreateDatabase();
        await Save(database, static changes => changes.AddManualEntry(new ScanPage(Unknown, "title")));
        await database.RunBoth();

        var classification = await ReadClassification(database, Unknown);

        Assert.Equal(expected: DocType.Title, actual: classification?.Type);
    }

    [Fact]
    public async Task EntriesOutliveTheirSources()
    {
        await using var database = await CreateDatabase();
        await Save(database, static changes => changes.AddManualEntry(Typed(First)));
        await Save(database, static changes => changes.Retract(Scan.NewKey("ion.pdf")));

        var entered = Typed(First);
        Assert.Equal(expected: entered, actual: await ReadClassification(database, First));
        Assert.Null(await ReadClassification(database, Second));
    }

    [Fact]
    public async Task ChangesThatDoNothingAreCounted()
    {
        await using var database = await CreateDatabase();
        await Save(database, static changes => changes.AddManualEntry(Typed(First)));

        static void ChangeNothing(ChangeSet changes)
        {
            changes.AddManualEntry(Typed(First));
            changes.WithdrawManualEntry(Classification.NewKey(Second));
        }
        var again = await Save(database, ChangeNothing);
        Assert.Equal(expected: Counts.Of(unchanged: 2), actual: again);

        var replaced = await Save(database, static changes => changes.AddManualEntry(Typed(First, "Ada")));
        Assert.Equal(expected: Counts.Of(manualEntries: 1), actual: replaced);
    }

    [Fact]
    public async Task AllFormsOfEntriesAreAccepted()
    {
        await using var database = await RuleDatabase<ByHandKinds>.Create(static facts => new ByHandKinds(facts));
        var kind = database.Declarations.Classifications;
        var pages = Enumerable.Range(start: 1, count: 12)
            .Select(static number => new PageKey("a", number))
            .ToArray();
        Fact<Classification> Fact(int index) => kind.NewFact(Typed(pages[index]));

        using (var changes = database.Partition.NewChangeSet())
        {
            var first = Typed(pages[0]);
            changes.AddManualEntry(first);
            changes.AddManualEntry(Fact(1));
            Fact third = Fact(2);
            changes.AddManualEntry(third);
            List<Classification> objects = [Typed(pages[3])];
            changes.AddManualEntryRange(objects);
            List<Fact<Classification>> facts = [Fact(4)];
            changes.AddManualEntryRange(facts);
            List<Fact> untyped = [Fact(5)];
            changes.AddManualEntryRange(untyped);
            changes.AddManualEntryRange<Classification>([Typed(pages[6]), Typed(pages[7])]);
            changes.AddManualEntryRange<Classification>([Fact(8), Fact(9)]);
            changes.AddManualEntryRange([(Fact) Fact(10), (Fact) Fact(11)]);
            var counts = await changes.Save(Ct);
            Assert.Equal(expected: Counts.Of(manualEntries: pages.Length), actual: counts);
        }
        var saved = await database.ReadCurrent<Classification>();
        Assert.Equal(expected: pages, actual: saved.Select(static classification => classification.Page));

        using (var changes = database.Partition.NewChangeSet())
        {
            var keys = pages.Select(static page => Classification.NewKey(page))
                .ToArray();
            changes.WithdrawManualEntryRange(keys.Take(5));
            changes.WithdrawManualEntryRange(keys.AsSpan(5));
            var counts = await changes.Save(Ct);
            Assert.Equal(expected: Counts.Of(withdrawnEntries: pages.Length), actual: counts);
        }
    }

    [Fact]
    public async Task InputFactsHaveNoEntries()
    {
        await using var database = await CreateDatabase();
        using var changes = database.Partition.NewChangeSet();

        Assert.Throws<ArgumentException>(() => changes.AddManualEntry(new Scan("ion.pdf", PageCount: 1)));
        Assert.Throws<ArgumentException>(() => changes.WithdrawManualEntry(Scan.NewKey("ion.pdf")));

        await using var entries = database.Partition.QueryManualEntries<Scan>(Ct);
        Assert.Equal(expected: 0, actual: await entries.CountAsync(Ct));
    }

    [Fact]
    public async Task ReadingEntries()
    {
        await using var database = await CreateDatabase();
        var before = DateTimeOffset.UtcNow.AddSeconds(-1);
        await Save(database, static changes => changes.AddManualEntry(Typed(First), note: "typo"));
        await Save(database, static changes => changes.Retract(Classification.NewKey(Second)));

        await using var query = database.Partition.QueryManualEntries<Classification>(Ct);
        var entries = await query.ToListAsync(Ct);

        Assert.Equal(expected: 2, actual: entries.Count);
        Assert.Equal(expected: Typed(First), actual: entries[0].Fact?.GetValue());
        Assert.Equal(expected: "typo", actual: entries[0].Note);
        Assert.InRange(entries[0].EnteredAt, low: before, high: DateTimeOffset.UtcNow.AddSeconds(1));
        Assert.Equal(expected: First, actual: entries[0].Key.Page.GetValue());
        Assert.Equal(expected: "Classification { Page.Pdf = ion.pdf, Page.Number = 1 }", actual: entries[0].Key.ToString());

        Assert.Null(entries[1].Fact);
        Assert.Null(entries[1].Note);
        Assert.Equal(expected: Second, actual: entries[1].Key.Page.GetValue());
        Assert.NotEqual(expected: entries[0].Key, actual: entries[1].Key);
        Assert.Equal(
            expected: "No Classification { Page.Pdf = ion.pdf, Page.Number = 2 }",
            actual: entries[1].ToString());

        var error = Assert.Throws<InvalidOperationException>(() => entries[0].Key.Type);
        Assert.Contains(expectedSubstring: "only a key", actualString: error.Message, StringComparison.Ordinal);
        Assert.Throws<InvalidOperationException>(() => entries[0].Key.GetValue());
        Assert.Throws<InvalidOperationException>(() => default(ManualEntry<Classification>).Key);

        await query.DisposeAsync();
        Assert.Throws<ObjectDisposedException>(() => entries[0].Note);
        Assert.Throws<ObjectDisposedException>(() => entries[1].Key.Page.GetValue());
    }

    [Fact]
    public async Task EntriesCanBeFiltered()
    {
        await using var database = await CreateDatabase();
        var year = database.Partition;
        var kind = database.Engine.FindKind<Classification>();
        await Save(database, static changes => changes.AddManualEntryRange<Classification>([Typed(First), Typed(Unknown)]));
        await Save(database, static changes => changes.Retract(Classification.NewKey(Second)));

        await AssertPages([First, Second, Unknown], year.QueryManualEntries<Classification>(Ct));
        await AssertPages([First, Unknown], year.QueryManualEntries(kind.Filter(c => c.Name == "Ion"), Ct));
        await AssertPages([First, Second], year.QueryManualEntries(kind.Filter(c => c.Page.Pdf == "ion.pdf"), Ct));
        // The engine cannot check these. Nothing but the key is known of the retracted fact.
#pragma warning disable FL0013
        await AssertPages([Second], year.QueryManualEntries(kind.Filter(c => c.Page.Number > 1), Ct));
        await AssertPages([Second], year.QueryManualEntries(kind.Filter(c => c.Page == Second), Ct));
        await AssertPages([First, Unknown], year.QueryManualEntries(kind.Filter(c => c.Name!.Length > 1), Ct));
#pragma warning restore FL0013
        await AssertPages([First, Unknown], year.QueryManualEntries(kind.Filter(c => c.Count == null), Ct));

        static async Task AssertPages(PageKey[] expected, QueryResult<ManualEntry<Classification>> entries)
        {
            await using (entries)
            {
                var pages = await entries.Select(static entry => entry.Key.Page.GetValue())
                    .ToListAsync(Ct);
                Assert.Equal(expected, actual: pages);
            }
        }
    }

    [Fact]
    public async Task EntriesOfUntypedKinds()
    {
        await using var database = await RuleDatabase<ByHandKinds>.Create(static facts => new ByHandKinds(facts));
        var kinds = database.Declarations;
        using (var changes = database.Partition.NewChangeSet())
        {
            changes.AddManualEntry(Typed(First));
            changes.AddManualEntry(Typed(Unknown));
            changes.Retract(Classification.NewKey(Second));
            await changes.Save(Ct);
        }

        await using var all = database.Partition.QueryManualEntries(kinds.Classifications, Ct);
        var texts = await all.Select(static entry => entry.ToString())
            .ToListAsync(Ct);
        Assert.Equal(expected: 3, actual: texts.Count);
        Assert.Equal(expected: "No Classification { Page.Pdf = ion.pdf, Page.Number = 2 }", actual: texts[2]);

        Filter ofIon = kinds.Pdf.EqualTo("ion.pdf");
        await using var entries = database.Partition.QueryManualEntries(kinds.Classifications, ofIon, Ct);
        var numbers = await entries.Select(entry => entry.Key.GetValue(kinds.Number))
            .ToListAsync(Ct);
        Assert.Equal(expected: [1, 2], actual: numbers);

        // Such a kind reads its keys in another way than generated code.
#pragma warning disable FL0013
        await using var second = database.Partition.QueryManualEntries(kinds.Classifications.Filter(c => c.Page == Second), Ct);
#pragma warning restore FL0013
        var found = await second.SingleAsync(Ct);
        Assert.Null(found.Fact);

        await using var outdated = database.Partition.QueryOutdatedManualEntries(kinds.Classifications, ofIon, Ct);
        Assert.Equal(expected: 0, actual: await outdated.CountAsync(Ct));
    }

    [Fact]
    public async Task EntriesWhoseJobsChangedAreOutdated()
    {
        await using var database = await CreateDatabase();
        var year = database.Partition;
        var kind = database.Engine.FindKind<Classification>();
        var then = await ReadClassification(database, First);
        await Save(database, static changes => changes.AddManualEntry(Typed(First), note: "typo"));
        await using (var none = year.QueryOutdatedManualEntries<Classification>(Ct))
        {
            Assert.Equal(expected: 0, actual: await none.CountAsync(Ct));
        }

        // The job then classifies the page as another type.
        await Save(database, static changes => changes.AddManualEntry(new ScanPage(First, "body")));
        await database.RunBoth();

        await using (var outdated = year.QueryOutdatedManualEntries(kind.Filter(c => c.Page.Number == 1), Ct))
        {
            var found = await outdated.SingleAsync(Ct);
            Assert.Equal(expected: Typed(First), actual: found.Entry.Fact?.GetValue());
            Assert.Equal(expected: "typo", actual: found.Entry.Note);
            Assert.Equal(expected: then, actual: found.JobsThen?.GetValue());
            Assert.Equal(expected: DocType.Other, actual: found.JobsNow?.Type);
        }

        // Entering the value again says that it is still right.
        var counts = await Save(database, static changes => changes.AddManualEntry(Typed(First)));
        Assert.Equal(expected: Counts.Of(manualEntries: 1), actual: counts);
        await using var cleared = year.QueryOutdatedManualEntries<Classification>(Ct);
        Assert.Equal(expected: 0, actual: await cleared.CountAsync(Ct));
    }

    /// <summary>Declares the kinds by hand, so that there are ids to filter with.</summary>
    private sealed class ByHandKinds
    {
        internal ByHandKinds(FactsBuilder facts)
        {
            facts.Kind<ScanPage>();
            var classifications = facts.AddKind<Classification>("Classification");
            Pdf = classifications.AddProperty<string>("Page.Pdf", PropertyFlags.Key);
            Number = classifications.AddProperty<int>("Page.Number", PropertyFlags.Key);
            classifications.AddProperty<DocType>("Type");
            classifications.AddOptionalProperty<string>("Name");
            classifications.AddOptionalProperty<int>("Count");
            Classifications = classifications;
            facts.Rule<ClassifyInputs>()
                .Producing<Classification>()
                .Create("classify", version: 1)
                .Anchor(i => i.Page);
        }

        internal FactKind<Classification> Classifications { get; }

        internal PropertyId<string> Pdf { get; }

        internal PropertyId<int> Number { get; }
    }
}

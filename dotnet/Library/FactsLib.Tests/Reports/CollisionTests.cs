namespace FactsLib.Tests;

/// <summary>Chapter 14 of the guide.</summary>
public sealed class CollisionTests
{
    private static readonly PageKey Shared = new("shared", 1);

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    /// <summary>Every scan outputs the same page, whose text is the scanner.</summary>
    private static async Task RunSplit(RuleDatabase<ThesisRules> database)
    {
        var split = database.Declarations.Split.RunWith(
            static (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    var scan = job.Inputs.Pdf.GetValue();
                    var page = new ScanPage(Shared, Text: scan.Scanner ?? "none");
                    job.Complete([page]);
                }
                return Task.CompletedTask;
            },
            chunkSize: 1);
        var classify = database.Declarations.Classify.RunWith(ThesisJobs.Classify, chunkSize: 10);
        await database.RunOnce(split, classify);
    }

    private static async Task Retract(RuleDatabase<ThesisRules> database, string path)
    {
        using var changes = database.Partition.NewChangeSet();
        changes.Retract(Scan.NewKey(path));
        await changes.Save(Ct);
    }

    private static async Task AssertPage(RuleDatabase<ThesisRules> database, string text)
    {
        var page = Assert.Single(await database.ReadCurrent<ScanPage>());
        Assert.Equal(expected: text, actual: page.Text);
    }

    [Fact]
    public async Task TheJobThatJoinedFirstIsTheHolder()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var ivanov = new Scan("ivanov.pdf", PageCount: 1, Scanner: "first");
        // It sorts before the other, so that only the order of joining can decide.
        var copy = new Scan("ivanov (2).pdf", PageCount: 1, Scanner: "second");
        await database.Record(ivanov);
        await RunSplit(database);
        await database.Record(copy);
        await RunSplit(database);
        await AssertPage(database, "first");

        await Retract(database, ivanov.Path);
        await AssertPage(database, "second");

        await database.Record(ivanov);
        await AssertPage(database, "second");
        await RunSplit(database);
        await AssertPage(database, "second");
    }

    [Fact]
    public async Task TheReportNamesAllJobs()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var year = database.Partition;
        foreach (var name in (string[]) ["ivanov", "ada", "maria"])
        {
            await database.Record(new Scan($"{name}.pdf", PageCount: 1, Scanner: name));
            await RunSplit(database);
        }

        await using var collisions = year.QueryCollisions<ScanPage>(Ct);
        var collision = await collisions.SingleAsync(Ct);

        Assert.Equal(expected: Shared, actual: collision.Key.Key.GetValue());
        Assert.True(collision.Differs);
        Assert.False(collision.HasManualEntry);
        Assert.Same(expected: database.Declarations.Split, actual: collision.Holder.Job.Rule);
        Assert.Equal(expected: "split(ivanov.pdf)", actual: collision.Holder.Job.ToString());
        Assert.Equal(expected: "ivanov", actual: collision.Holder.Fact.Text.GetValue());
        Assert.StartsWith("split(ivanov.pdf): ScanPage {", collision.Holder.ToString(), StringComparison.Ordinal);

        var heldBack = collision.HeldBack;
        Assert.Equal(expected: 2, actual: heldBack.Count);
        var texts = new List<string>();
        foreach (var candidate in heldBack)
        {
            texts.Add(candidate.Fact.Text.GetValue());
        }
        Assert.Equal(expected: ["ada", "maria"], actual: texts);
        Assert.Equal(expected: "split(maria.pdf)", actual: heldBack[1].Job.ToString());
        Assert.Throws<ArgumentOutOfRangeException>(() => heldBack[2]);
        Assert.Throws<ArgumentOutOfRangeException>(() => heldBack[-1]);

        await collisions.DisposeAsync();
        Assert.Throws<ObjectDisposedException>(() => collision.Differs);
        Assert.Throws<ObjectDisposedException>(() => collision.Holder.Job.ToString());
    }

    [Fact]
    public async Task ACollisionCanHaveEqualValuesAndAManualEntry()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var first = new Scan("a.pdf", PageCount: 1);
        var second = new Scan("b.pdf", PageCount: 1);
        await database.Record(first, second);
        await RunSplit(database);
        using (var changes = database.Partition.NewChangeSet())
        {
            changes.AddManualEntry(new ScanPage(Shared, "typed"));
            await changes.Save(Ct);
        }
        await AssertPage(database, "typed");

        await using var collisions = database.Partition.QueryCollisions<ScanPage>(Ct);
        var collision = await collisions.SingleAsync(Ct);

        Assert.False(collision.Differs);
        Assert.True(collision.HasManualEntry);
        Assert.Equal(expected: "none", actual: collision.Holder.Fact.Text.GetValue());
    }

    [Fact]
    public async Task CollisionsAreFilteredByKey()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var year = database.Partition;
        var first = new Scan("a.pdf", PageCount: 1);
        var second = new Scan("b.pdf", PageCount: 1);
        await database.Record(first, second);
        await RunSplit(database);
        var pages = database.Engine.FindKind<ScanPage>();

        Assert.Equal(expected: 1, actual: await Count(year.QueryCollisions(pages.Filter(p => p.Key.Pdf == "shared"), Ct)));
        Assert.Equal(expected: 0, actual: await Count(year.QueryCollisions(pages.Filter(p => p.Key.Pdf == "other"), Ct)));
        // The library itself checks these, since the engine cannot.
#pragma warning disable FL0013
        Assert.Equal(expected: 1, actual: await Count(year.QueryCollisions(pages.Filter(p => p.Key.Number > 0), Ct)));
        Assert.Equal(expected: 0, actual: await Count(year.QueryCollisions(pages.Filter(p => p.Key.Number > 1), Ct)));

        Assert.Throws<ArgumentException>(Discard(() => year.QueryCollisions(pages.Filter(p => p.Text.Length > 1), Ct)));
#pragma warning restore FL0013
        Assert.Throws<ArgumentException>(Discard(() => year.QueryCollisions(pages.Filter(p => p.Text == "none"), Ct)));

        static async Task<int> Count(QueryResult<Collision<ScanPage>> collisions)
        {
            await using (collisions)
            {
                return await collisions.CountAsync(Ct);
            }
        }

        // It throws before there is a result to dispose.
        static Func<object> Discard(Func<object> query) => query;
    }

    [Fact]
    public async Task CollisionsOfUntypedKinds()
    {
        await using var database = await RuleDatabase<Untyped>.Create(static facts => new Untyped(facts));
        var ids = database.Declarations;
        foreach (var number in (int[]) [1, 2])
        {
            using var changes = database.Partition.NewChangeSet();
            var page = ids.Page
                .NewFact()
                .Set(ids.Number, number)
                .Set(ids.IsScanned, value: true);
            changes.Record(page);
            await changes.Save(Ct);
        }
        await database.RunOnce(ids.Count.RunWith(
            (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    var page = job.GetInput(ids.PageInput);
                    var total = ids.Total
                        .NewFact()
                        .Set(ids.Name, "pages")
                        .Set(ids.Value, page.GetValue(ids.Number));
                    job.Complete(total);
                }
                return Task.CompletedTask;
            },
            chunkSize: 10));

        await using var collisions = database.Partition.QueryCollisions(ids.Total, ids.Name.EqualTo("pages"), Ct);
        var collision = await collisions.SingleAsync(Ct);

        Assert.Equal(expected: "pages", actual: collision.Key.GetValue(ids.Name));
        Assert.Equal(expected: "Total { Name = pages }", actual: collision.Key.ToString());
        Assert.Throws<InvalidOperationException>(() => collision.Key.GetValue(ids.Value));
        Assert.Same(expected: ids.Count, actual: collision.Holder.Job.Rule);
        Assert.Equal(expected: "count(1)", actual: collision.Holder.Job.ToString());
        var other = Assert.Single(collision.HeldBack);
        Assert.Equal(expected: 2, actual: other.Fact.GetValue(ids.Value));
        Assert.Equal(expected: 2, actual: other.Job.Key?.GetValue(ids.Number));

        Assert.Throws<ArgumentException>(() => (object) database.Partition.QueryCollisions(ids.Total, ids.Value.EqualTo(1), Ct));
    }

    [Fact]
    public async Task AJobPrintsTheBytesOfItsKey()
    {
        await using var database = await RuleDatabase<KeyedByBytes>.Create(static facts => new KeyedByBytes(facts));
        var ids = database.Declarations;
        using (var changes = database.Partition.NewChangeSet())
        {
            foreach (var bytes in (byte[][]) [[1, 2], [1, 255]])
            {
                changes.Record(ids.Blob.NewFact().Set(ids.Bytes, bytes));
            }
            await changes.Save(Ct);
        }
        await database.RunOnce(ids.Count.RunWith(
            (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    job.Complete(ids.Total.NewFact().Set(ids.Name, "blobs"));
                }
                return Task.CompletedTask;
            },
            chunkSize: 10));

        await using var collisions = database.Partition.QueryCollisions(ids.Total, Ct);
        var collision = await collisions.SingleAsync(Ct);
        Assert.Equal(expected: "count(0102)", actual: collision.Holder.Job.ToString());
        var other = Assert.Single(collision.HeldBack);
        Assert.Equal(expected: "count(01ff)", actual: other.Job.ToString());
        Assert.Equal(expected: "Blob { Bytes = 01ff }", actual: other.Job.Key?.ToString());
    }

    private sealed class KeyedByBytes
    {
        internal KeyedByBytes(FactsBuilder facts)
        {
            var blob = facts.AddKind("Blob");
            Blob = blob;
            Bytes = blob.AddProperty<byte[]>("Bytes", PropertyFlags.Key);
            var total = facts.AddKind("Total");
            Total = total;
            Name = total.AddProperty<string>("Name", PropertyFlags.Key);
            var count = facts.Rule()
                .Producing(total)
                .Create("count", version: 1);
            Count = count;
            count.Anchor("Blob", blob);
        }

        internal FactKind Blob { get; }
        internal PropertyId<byte[]> Bytes { get; }
        internal FactKind Total { get; }
        internal PropertyId<string> Name { get; }
        internal Rule Count { get; }
    }

    private sealed class Untyped
    {
        internal Untyped(FactsBuilder facts)
        {
            var page = facts.AddKind("Page");
            Page = page;
            Number = page.AddProperty<int>("Number", PropertyFlags.Key);
            IsScanned = page.AddProperty<bool>("IsScanned");
            var total = facts.AddKind("Total");
            Total = total;
            Name = total.AddProperty<string>("Name", PropertyFlags.Key);
            Value = total.AddProperty<int>("Value");
            var count = facts.Rule()
                .Producing(total)
                .Create("count", version: 1);
            Count = count;
            PageInput = count.Anchor("Page", page);
        }

        internal FactKind Page { get; }
        internal PropertyId<int> Number { get; }
        internal PropertyId<bool> IsScanned { get; }
        internal FactKind Total { get; }
        internal PropertyId<string> Name { get; }
        internal PropertyId<int> Value { get; }
        internal Rule Count { get; }
        internal InputId PageInput { get; }
    }
}

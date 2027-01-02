using System.Linq.Expressions;

namespace FactsLib.Tests;

public sealed record OptionalFilterFact(
    string Key,
    DateOnly? OptDate,
    DateTimeOffset? OptTimestamp,
    Guid? OptToken,
    Hash<string>? OptTextHash,
    Fingerprint<string>? OptTextFp);

internal sealed record FilterSearch(FilterRange Range, int? Highest)
{
    internal const int DefaultLowest = 7;
    internal static readonly int Limit = 8;
    internal static FilterSearch Default { get; } = new(new FilterRange(DefaultLowest), Highest: null);
}

internal readonly record struct FilterRange(int Lowest)
{
    internal int Broken => throw new NotSupportedException();
}

internal sealed record FilterDefault(int Value)
{
    public static implicit operator int(FilterDefault? value) => value?.Value ?? 9;
}

internal static class UnrelatedHelper
{
    internal static int GetValue(ComputedCollisionFact fact, int offset) => fact.Id + offset;
}

public sealed class LambdaFilterTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task LambdaFilters_OptionalNonConvertibleStructs_CompareAgainstNonNullableValues()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string dbPath = temp.PathOf("opt-filters.db");

        var facts = new FactsBuilder();
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        FactKindBuilder<OptionalFilterFact> kind = facts.AddKind<OptionalFilterFact>("OptionalFilterFact");
        kind.AddProperty<string>("Key", PropertyFlags.Key);
        kind.AddOptionalProperty<DateOnly>("OptDate");
        kind.AddOptionalProperty<DateTimeOffset>("OptTimestamp");
        kind.AddOptionalProperty<Guid>("OptToken");
        kind.AddOptionalProperty<Hash<string>>("OptTextHash");
        kind.AddOptionalProperty<Fingerprint<string>>("OptTextFp");
        FactKind<OptionalFilterFact> filtered = kind;

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", TestHandlers.Migrate, ct);
        var opts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using Partition part = await engine.OpenPartition(years, new Year(2026), opts, ct);

        var targetDate = new DateOnly(2026, 6, 15);
        var targetTs = new DateTimeOffset(2026, 6, 15, 12, 0, 0, TimeSpan.Zero);
        var targetGuid = Guid.Parse("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
        Hash<string> targetHash = Hash.Of("hello");
        Fingerprint<string> targetFp = Fingerprint.Of("world");

        var full = new OptionalFilterFact("full", targetDate, targetTs, targetGuid, targetHash, targetFp);
        var empty = new OptionalFilterFact("empty", OptDate: null, OptTimestamp: null, OptToken: null, OptTextHash: null, OptTextFp: null);

        using (ChangeSet cs = part.NewChangeSet())
        {
            cs.RecordRange([full, empty]);
            await cs.Save(ct);
        }

        Assert.Equal(["full"], await QueryKeys(part.QueryCurrent(filtered.Filter(x => x.OptDate == targetDate), ct)));
        Assert.Equal(["full"], await QueryKeys(part.QueryCurrent(filtered.Filter(x => x.OptTimestamp == targetTs), ct)));
        Assert.Equal(["full"], await QueryKeys(part.QueryCurrent(filtered.Filter(x => x.OptToken == targetGuid), ct)));
        Assert.Equal(["full"], await QueryKeys(part.QueryCurrent(filtered.Filter(x => x.OptTextHash == targetHash), ct)));
        Assert.Equal(["full"], await QueryKeys(part.QueryCurrent(filtered.Filter(x => x.OptTextFp == targetFp), ct)));
        Assert.Equal(["empty"], await QueryKeys(part.QueryCurrent(filtered.Filter(x => x.OptDate == null), ct)));

        static async Task<List<string>> QueryKeys(QueryResult<Accessor<OptionalFilterFact>> query)
        {
            await using var rows = query;
            var keys = new List<string>();
            await foreach (Accessor<OptionalFilterFact> row in rows)
            {
                keys.Add(row.GetValue().Key);
            }
            return keys;
        }
    }

    [Fact]
    public void TheEngineSearchesForObjectsThatAreNull()
    {
        var facts = new FactsBuilder();
        FactKind<Sample> samples = facts.Kind<Sample>();
        var kind = samples.RequireSchema();

        AssertSearched(static sample => sample.Spare == null);
        AssertSearched(static sample => sample.Spare != null && sample.Id == 1);
        AssertSearched(static sample => null == sample.Scan);
        AssertSearched(static sample => sample.Photo == null);

        void AssertSearched(Expression<Func<Sample, bool>> filter)
        {
            var compiled = LambdaFilterCompiler.Compile(kind, filter);
            Assert.NotNull(compiled.Engine);
            Assert.Null(compiled.Library);
        }
    }

    [Fact]
    public void AFilterReadsTheMembersOfItsValues()
    {
        var search = new FilterSearch(new FilterRange(Lowest: 5), Highest: 6);
        FilterSearch? nothing = null;
        FilterDefault? noDefault = null;

        Assert.Equal(expected: 5, Evaluate(() => search.Range.Lowest));
        Assert.Equal(expected: 6, Evaluate(() => search.Highest!.Value));
        Assert.Equal(expected: 7, Evaluate(static () => FilterSearch.Default.Range.Lowest));
        Assert.Equal(expected: 8, Evaluate(static () => FilterSearch.Limit));
        Assert.Equal(expected: 9, actual: Evaluate(() => noDefault));
        AssertFails<NullReferenceException>(() => nothing!.Range.Lowest);
        AssertFails<NotSupportedException>(() => search.Range.Broken);

        static object? Evaluate(Expression<Func<int>> value) => LambdaFilterCompiler.Evaluate(value.Body);

        static void AssertFails<TException>(Expression<Func<int>> value) where TException : Exception
        {
            Assert.Throws<TException>(() => Evaluate(value));
        }
    }

    [Fact]
    public async Task LambdaFilter_CastsExtraPropertiesAndUnrelatedGetValueWorkAccurately()
    {
        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        var years = facts.PartitionKey<Year>();
        var builder = facts.Kind<ComputedCollisionFact>();
        var scanner = builder.AddOptionalProperty<string>("Scanner");
        var operatorName = builder.AddOptionalProperty<string>("Operator");
        FactKind<ComputedCollisionFact> kind = builder;

        var dbPath = temp.PathOf("lambda.db");
        var dbConn = $"Data Source={dbPath}";
        await using var engine = await facts.Open(dbConn, TestHandlers.Migrate, Ct);
        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using var part = await engine.OpenPartition(years, new Year(2026), openOpts, Ct);

        using (var cs = part.NewChangeSet())
        {
            var f1 = kind.NewFact(new ComputedCollisionFact(1, 10, "one"));
            f1.Set(scanner, "Canon");
            var f2 = kind.NewFact(new ComputedCollisionFact(3, null, "three"));
            f2.Set(scanner, "Epson");
            var f3 = kind.NewFact(new ComputedCollisionFact(4, 40, "four"));
            f3.Set(scanner, "Canon");
            cs.RecordRange([f1, f2, f3]);
            await cs.Save(Ct);
        }

        // Float cast must truncate (3.7 -> 3), NOT round (3.7 -> 4).
        double d = 3.7;
        var truncated = await CollectIds(part.QueryCurrent(kind.Filter(x => x.Id == (int) d), Ct));
        Assert.Equal(expected: [3], actual: truncated);

        // Unchecked narrowing long -> int must wrap (0x1_0000_0001L -> 1), NOT throw OverflowException.
        long big = 0x1_0000_0001L;
        var narrowed = await CollectIds(part.QueryCurrent(kind.Filter(x => x.Id == (int) big), Ct));
        Assert.Equal(expected: [1], actual: narrowed);

        // Explicit cast of null int? to int must throw InvalidOperationException, NOT match missing rows.
        int? nullInt = null;
        await Assert.ThrowsAsync<InvalidOperationException>(async () =>
        {
            await using var found = part.QueryCurrent(kind.Filter(x => x.OptId == (int) nullInt!), Ct);
            await foreach (var _ in found)
            {
            }
        });

        // C# computed property `Scanner` (int => 42) must not collide with extra string property `"Scanner"`.
#pragma warning disable FL0013
        var computedMatches = await CollectIds(part.QueryCurrent(kind.Filter(x => x.Scanner == 42), Ct));
#pragma warning restore FL0013
        Assert.Equal(expected: [1, 3, 4], actual: computedMatches);

        // Extra property read through Facts.GetValue must filter properly.
        var extraQuery = part.QueryCurrent(kind.Filter(x => Facts.GetValue(x, scanner) == "Canon"), Ct);
        var extraMatches = await CollectIds(extraQuery);
        Assert.Equal(expected: [1, 4], actual: extraMatches);

        // A filter keeps the property that it was made with.
        var chosen = scanner;
#pragma warning disable FL0013
        var ofChosen = kind.Filter(x => Facts.GetValue(x, chosen) == "Canon" && x.Id > 0);
#pragma warning restore FL0013
        chosen = operatorName;
        Assert.NotEqual(expected: scanner, actual: chosen);
        var chosenMatches = await CollectIds(part.QueryCurrent(ofChosen, Ct));
        Assert.Equal(expected: [1, 4], actual: chosenMatches);

        // A missing value differs from every value.
        var notTenQuery = part.QueryCurrent(kind.Filter(x => x.OptId != 10), Ct);
        var notTenMatches = await CollectIds(notTenQuery);
        Assert.Equal(expected: [3, 4], actual: notTenMatches);

        var presentQuery = part.QueryCurrent(kind.Filter(x => x.OptId != null), Ct);
        var presentMatches = await CollectIds(presentQuery);
        Assert.Equal(expected: [1, 4], actual: presentMatches);

        var neitherQuery = part.QueryCurrent(kind.Filter(x => !(x.OptId == null || x.Id == 1)), Ct);
        var neitherMatches = await CollectIds(neitherQuery);
        Assert.Equal(expected: [4], actual: neitherMatches);

        // Unrelated static method named GetValue must not be rewritten as Facts.GetValue.
#pragma warning disable FL0013
        var unrelatedQuery = part.QueryCurrent(kind.Filter(x => UnrelatedHelper.GetValue(x, 10) == 13), Ct);
#pragma warning restore FL0013
        var unrelatedMatches = await CollectIds(unrelatedQuery);
        Assert.Equal(expected: [3], actual: unrelatedMatches);
    }

    private static async Task<List<int>> CollectIds(QueryResult<Accessor<ComputedCollisionFact>> query)
    {
        await using var rows = query;
        var ids = new List<int>();
        await foreach (var row in rows)
        {
            ids.Add(row.Id);
        }
        return ids;
    }
}

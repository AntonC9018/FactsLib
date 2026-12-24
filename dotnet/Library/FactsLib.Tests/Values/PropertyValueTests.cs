namespace FactsLib.Tests;

/// <summary>Every property type, written and read through each path that handles it.</summary>
public sealed class PropertyValueTests
{
    private static readonly WideFact Full = CreateFull();

    private static readonly WideFact Empty = new(
        Id: 2,
        SByte: null,
        Byte: null,
        Short: null,
        UShort: null,
        UInt: null,
        Long: null,
        Flag: null,
        Date: null,
        Time: null,
        Token: null,
        Text: null,
        Hash: null,
        Print: null,
        Nested: null);

    [Fact]
    public async Task ByHandFactsRoundTrip()
    {
        await using var store = await Store.Open();
        var rows = await store.Record(Full, Empty);

        Assert.Equal(Full, rows[0].GetValue());
        Assert.Equal(Empty, rows[1].GetValue());
    }

    [Fact]
    public async Task TypedReadsReturnWhatWasRecorded()
    {
        await using var store = await Store.Open();
        var rows = await store.Record(Full, Empty);
        var full = rows[0];
        var empty = rows[1];

        Assert.Equal(Full.SByte, full.GetValue(store.SByte));
        Assert.Equal(Full.Byte, full.GetValue(store.Byte));
        Assert.Equal(Full.Short, full.GetValue(store.Short));
        Assert.Equal(Full.UShort, full.GetValue(store.UShort));
        Assert.Equal(Full.UInt, full.GetValue(store.UInt));
        Assert.Equal(Full.Long, full.GetValue(store.Long));
        Assert.Null(empty.GetValue(store.SByte));
        Assert.Null(empty.GetAccessor(store.SByte));
    }

    [Fact]
    public async Task RowsAreEqualOnlyIfEveryValueIs()
    {
        await using var store = await Store.Open();
        var before = await store.Record(Full, Empty);
        var emptyText = Empty with
        {
            Text = "",
        };
        var after = await store.Record(Full, emptyText);

        Assert.Equal(before[0], after[0]);
        Assert.Equal(before[0].GetHashCode(), after[0].GetHashCode());
        Assert.NotEqual(before[0], before[1]);
        // Empty text is not missing text.
        Assert.NotEqual(before[1], after[1]);
    }

    [Fact]
    public async Task FiltersFindEnumsOfEveryWidth()
    {
        await using var store = await Store.Open();
        await store.Record(Full, Empty);

        Filter<WideFact>[] filters =
        [
            store.SByte.EqualTo(SByteEnum.Min),
            store.Byte.EqualTo(ByteEnum.Max),
            store.Short.EqualTo(ShortEnum.Min),
            store.UShort.EqualTo(UShortEnum.Max),
            store.UInt.EqualTo(UIntEnum.Max),
            store.Long.EqualTo(LongEnum.Min),
        ];
        foreach (var filter in filters)
        {
            var row = Assert.Single(await store.Query(filter));
            Assert.Equal(Full, row.GetValue());
        }
    }

    [Fact]
    public async Task FilterWithMoreThan900ConditionsIsRefused()
    {
        await using var store = await Store.Open();
        await store.Record(Full, Empty);

        var filter = store.Long.EqualTo(LongEnum.Min);
        for (var value = 1; value < 900; value++)
        {
            filter |= store.Long.EqualTo((LongEnum) value);
        }
        Assert.Single(await store.Query(filter));

        var tooLong = filter | store.Long.EqualTo((LongEnum) 900);
        var exception = await Assert.ThrowsAsync<ArgumentException>(() => store.Query(tooLong));
        Assert.Contains("at most 900 conditions", exception.Message);

        // Far deeper than the stack would allow.
        var deep = filter;
        for (var i = 0; i < 100_000; i++)
        {
            deep = !deep;
        }
        await Assert.ThrowsAsync<ArgumentException>(() => store.Query(deep));
    }

    [Fact]
    public void UnknownPropertyFlagsAreRefused()
    {
        var kind = new FactsBuilder().AddKind("Kind");
        Assert.Throws<ArgumentOutOfRangeException>(() => kind.AddProperty<int>("Id", (PropertyFlags) 64));
    }

    [Fact]
    public void KeyPropertyIsRequiredByKeyBuilder()
    {
        var builder = new FactsBuilder().AddKind("Kind");
        builder.AddProperty<int>("Id", PropertyFlags.Key);
        var name = builder.AddProperty<string>("Name");
        FactKind kind = builder;
        Assert.Throws<ArgumentException>(() => kind.NewKey().Set(name, "x"));
        Assert.Throws<ArgumentException>(() => kind.NewKey().Set(name, "x".AsSpan()));
        Assert.Throws<ArgumentException>(() => kind.NewKey().Set(name, "x"u8));
    }

    private static WideFact CreateFull()
    {
        var date = DateOnly.FromDayNumber(739_000);
        var time = DateTimeOffset.FromUnixTimeSeconds(1_780_000_000);
        var token = Guid.Parse("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
        var hash = Hash.Of("hash");
        var print = Fingerprint.Of("print");
        var nested = new Nested(7, "nested");
        return new WideFact(
            Id: 1,
            SByte: SByteEnum.Min,
            Byte: ByteEnum.Max,
            Short: ShortEnum.Min,
            UShort: UShortEnum.Max,
            UInt: UIntEnum.Max,
            Long: LongEnum.Min,
            Flag: true,
            Date: date,
            Time: time,
            Token: token,
            Text: "Größe",
            Hash: hash,
            Print: print,
            Nested: nested);
    }

    private enum SByteEnum : sbyte
    {
        Min = sbyte.MinValue,
    }

    private enum ByteEnum : byte
    {
        Max = byte.MaxValue,
    }

    private enum ShortEnum : short
    {
        Min = short.MinValue,
    }

    private enum UShortEnum : ushort
    {
        Max = ushort.MaxValue,
    }

    private enum UIntEnum : uint
    {
        Max = uint.MaxValue,
    }

    private enum LongEnum : long
    {
        Min = long.MinValue,
    }

    private sealed record Nested(int Number, string Label);

    private sealed record WideFact(
        int Id,
        SByteEnum? SByte,
        ByteEnum? Byte,
        ShortEnum? Short,
        UShortEnum? UShort,
        UIntEnum? UInt,
        LongEnum? Long,
        bool? Flag,
        DateOnly? Date,
        DateTimeOffset? Time,
        Guid? Token,
        string? Text,
        Hash<string>? Hash,
        Fingerprint<string>? Print,
        Nested? Nested);

    /// <summary>An open partition with the kind of <see cref="WideFact" />.</summary>
    private sealed class Store : IAsyncDisposable
    {
        private readonly TempFolder _temp = new();
        private readonly PropertyId<WideFact, int> _id;
        private FactsEngine? _engine;
        private Partition? _partition;
        private readonly List<QueryResult<Accessor<WideFact>>> _results = [];

        private Store(FactKindBuilder<WideFact> kind)
        {
            _id = kind.AddProperty<int>("Id", PropertyFlags.Key);
            SByte = kind.AddOptionalProperty<SByteEnum>("SByte");
            Byte = kind.AddOptionalProperty<ByteEnum>("Byte");
            Short = kind.AddOptionalProperty<ShortEnum>("Short");
            UShort = kind.AddOptionalProperty<UShortEnum>("UShort");
            UInt = kind.AddOptionalProperty<UIntEnum>("UInt");
            Long = kind.AddOptionalProperty<LongEnum>("Long");
            kind.AddOptionalProperty<bool>("Flag");
            kind.AddOptionalProperty<DateOnly>("Date");
            kind.AddOptionalProperty<DateTimeOffset>("Time");
            kind.AddOptionalProperty<Guid>("Token");
            kind.AddOptionalProperty<string>("Text");
            kind.AddOptionalProperty<Hash<string>>("Hash");
            kind.AddOptionalProperty<Fingerprint<string>>("Print");
            kind.AddOptionalProperty<int>("Nested.Number");
            kind.AddOptionalProperty<string>("Nested.Label");
        }

        internal OptionalPropertyId<WideFact, SByteEnum> SByte { get; }
        internal OptionalPropertyId<WideFact, ByteEnum> Byte { get; }
        internal OptionalPropertyId<WideFact, ShortEnum> Short { get; }
        internal OptionalPropertyId<WideFact, UShortEnum> UShort { get; }
        internal OptionalPropertyId<WideFact, UIntEnum> UInt { get; }
        internal OptionalPropertyId<WideFact, LongEnum> Long { get; }

        internal static async Task<Store> Open()
        {
            var ct = TestContext.Current.CancellationToken;
            var facts = new FactsBuilder();
            var partitionKeyBuilder = facts.AddPartitionKey();
            var year = partitionKeyBuilder.AddProperty<int>("Year");
            PartitionKey partitionKey = partitionKeyBuilder;
            var kind = facts.AddKind<WideFact>("Wide");
            var store = new Store(kind);
            var path = store._temp.PathOf("values.db");
            store._engine = await facts.Open($"Data Source={path}", ct);
            await store._engine.Migrate(ct);
            var options = new PartitionOptions
            {
                Mode = PartitionMode.OpenOrCreate,
            };
            var key = partitionKey.NewKey()
                .Set(year, 2026);
            store._partition = await store._engine.OpenPartition(key, options, ct);
            return store;
        }

        /// <summary>Records the facts and returns all current ones by id.</summary>
        internal async Task<List<Accessor<WideFact>>> Record(params WideFact[] facts)
        {
            using (var changes = _partition!.NewChangeSet())
            {
                changes.RecordRange(facts);
                await changes.Save(TestContext.Current.CancellationToken);
            }
            var result = _partition.QueryAllCurrent<WideFact>(TestContext.Current.CancellationToken);
            var rows = await Read(result);
            return [.. rows.OrderBy(row => row.GetValue(_id))];
        }

        internal Task<List<Accessor<WideFact>>> Query(Filter<WideFact> filter)
        {
            var result = _partition!.QueryCurrent(filter, TestContext.Current.CancellationToken);
            return Read(result);
        }

        /// <summary>Reads all rows, and keeps them readable until this is disposed.</summary>
        private async Task<List<Accessor<WideFact>>> Read(QueryResult<Accessor<WideFact>> result)
        {
            _results.Add(result);
            return await result.ToListAsync(TestContext.Current.CancellationToken);
        }

        public async ValueTask DisposeAsync()
        {
            foreach (var result in _results)
            {
                await result.DisposeAsync();
            }
            if (_partition is not null)
            {
                await _partition.DisposeAsync();
            }
            if (_engine is not null)
            {
                await _engine.DisposeAsync();
            }
            _temp.Dispose();
        }
    }
}

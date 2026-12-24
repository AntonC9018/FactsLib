namespace FactsLib.Tests;

public sealed class StoredValueTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task PropertyNarrowedToInt_ThrowsValueDoesNotFitException() =>
        await AssertDoesNotFit<long, int>(999_999_999_999);

    [Fact]
    public async Task PropertyChangedToDateOnly_ThrowsValueDoesNotFitException() =>
        await AssertDoesNotFit<long, DateOnly>(999_999_999_999);

    [Fact]
    public async Task PropertyChangedToEnum_ThrowsValueDoesNotFitException() =>
        await AssertDoesNotFit<long, DayOfWeek>(999_999_999_999);

    [Fact]
    public async Task PropertyChangedToGuid_ThrowsValueDoesNotFitException() =>
        await AssertDoesNotFit<byte[], Guid>([1, 2, 3]);

    [Fact]
    public async Task GuidIsStoredInTheByteOrderOfItsText()
    {
        var guid = Guid.Parse("00112233-4455-6677-8899-aabbccddeeff");
        var expected = Convert.FromHexString("00112233445566778899AABBCCDDEEFF");
        var bytes = await StoreAndReadAs<Guid, byte[]>(guid);
        Assert.Equal(expected, bytes);
        var read = await StoreAndReadAs<byte[], Guid>(expected);
        Assert.Equal(guid, read);
    }

    // Only another host of the engine can store such a timestamp.
    [Fact]
    public void TimestampOutOfRange_ThrowsValueDoesNotFitException() =>
        Assert.Throws<ValueDoesNotFitException>(() => PropertyCodec.FromUnixTicks(long.MaxValue));

    private static async Task AssertDoesNotFit<TStored, TRead>(TStored value)
        where TStored : notnull
        where TRead : notnull =>
        await Assert.ThrowsAsync<ValueDoesNotFitException>(() => StoreAndReadAs<TStored, TRead>(value));

    /// <summary>Stores a value, then reads it back with another C# type for the same property.</summary>
    private static async Task<TRead> StoreAndReadAs<TStored, TRead>(TStored value)
        where TStored : notnull
        where TRead : notnull
    {
        using var temp = new TempFolder();
        var dbPath = temp.PathOf("unfit.db");
        var connection = $"Data Source={dbPath}";
        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };

        var before = new FactsBuilder();
        var beforeYears = before.PartitionKey<Year>();
        var beforeBuilder = before.AddKind("Typed");
        var beforeId = beforeBuilder.AddProperty<int>("Id", PropertyFlags.Key);
        var stored = beforeBuilder.AddProperty<TStored>("Value");
        FactKind beforeKind = beforeBuilder;
        await using (var engine = await before.Open(connection, Ct))
        {
            await engine.Migrate(Ct);
            await using var part = await engine.OpenPartition(beforeYears, new Year(2026), openOpts, Ct);
            using var cs = part.NewChangeSet();
            var fact = beforeKind.NewFact();
            fact.Set(beforeId, 1);
            fact.Set(stored, value);
            cs.Record(fact);
            await cs.Save(Ct);
        }

        var after = new FactsBuilder();
        var afterYears = after.PartitionKey<Year>();
        var afterKind = after.AddKind("Typed");
        afterKind.AddProperty<int>("Id", PropertyFlags.Key);
        var read = afterKind.AddProperty<TRead>("Value");
        await using var reopened = await after.Open(connection, Ct);
        await reopened.Migrate(Ct);
        await using var reopenedPart = await reopened.OpenPartition(afterYears, new Year(2026), openOpts, Ct);
        var values = new List<TRead>();
        await using var rows = reopenedPart.QueryAllCurrent(afterKind, Ct);
        await foreach (var row in rows)
        {
            values.Add(row.GetValue(read));
        }
        return Assert.Single(values);
    }
}

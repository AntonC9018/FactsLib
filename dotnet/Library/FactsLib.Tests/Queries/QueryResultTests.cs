namespace FactsLib.Tests;

public sealed class QueryResultTests : IAsyncLifetime
{
    // More than two pages of 256.
    private const int ItemCount = 600;

    private readonly TempFolder _temp = new();
    private FactsEngine _engine = null!;
    private Partition _partition = null!;

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    public async ValueTask InitializeAsync()
    {
        var facts = new FactsBuilder();
        var years = facts.PartitionKey<Year>();
        facts.Kind<BulkItem>();
        _engine = await facts.Open($"Data Source={_temp.PathOf("results.db")}", Ct);
        await _engine.Migrate(Ct);
        var options = new PartitionOptions
        {
            Mode = PartitionMode.Create,
        };
        _partition = await _engine.OpenPartition(years, new Year(2026), options, Ct);
        await Record(firstId: 0, ItemCount);
    }

    public async ValueTask DisposeAsync()
    {
        await _engine.DisposeAsync();
        _temp.Dispose();
    }

    [Fact]
    public async Task EveryPageIsReadableUntilTheResultIsDisposed()
    {
        await using var items = _partition.QueryAllCurrent<BulkItem>(Ct);
        var rows = await items.ToListAsync(Ct);
        Assert.Equal(expected: ItemCount, actual: rows.Count);
        Assert.Equal(expected: "item", actual: rows[0].Text.GetValue());

        await items.DisposeAsync();

        AssertDisposed(() => rows[0].Text.GetValue());
        AssertDisposed(() => rows[^1].GetValue());
        var error = await Assert.ThrowsAsync<ObjectDisposedException>(async () => await items.CountAsync(Ct));
        Assert.Equal(expected: "The query result was disposed.", actual: error.Message);
        await items.DisposeAsync();
    }

    [Fact]
    public async Task ADisposedResultDoesNotAffectOthers()
    {
        await using var kept = _partition.QueryAllCurrent<BulkItem>(Ct);
        var row = await kept.FirstAsync(Ct);
        await using (var other = _partition.QueryAllCurrent<BulkItem>(Ct))
        {
            Assert.Equal(expected: ItemCount, actual: await other.CountAsync(Ct));
        }
        Assert.Equal(expected: "item", actual: row.Text.GetValue());
        Assert.Equal(expected: ItemCount, actual: await kept.CountAsync(Ct));
    }

    [Fact]
    public async Task EnumeratingAgainReturnsTheSameRows()
    {
        await using var items = _partition.QueryAllCurrent<BulkItem>(Ct);
        var first = await items.FirstAsync(Ct);
        var rows = await items.ToListAsync(Ct);
        await Record(firstId: ItemCount, count: 10);

        var again = await items.ToListAsync(Ct);

        Assert.Equal(expected: ItemCount, actual: rows.Count);
        Assert.Equal(expected: rows, actual: again);
        Assert.Equal(expected: first, actual: again[0]);
    }

    [Fact]
    public async Task SeveralEnumerationsAtOnceReadEveryRow()
    {
        await using var items = _partition.QueryAllCurrent<BulkItem>(Ct);
        var expected = Enumerable.Range(start: 0, ItemCount);

        var reading = Enumerable.Range(start: 0, count: 8)
            .Select(_ => Task.Run(ReadIds, Ct));
        var all = await Task.WhenAll(reading);

        Assert.All(all, ids => Assert.Equal(expected, actual: ids.Order()));

        async Task<List<int>> ReadIds()
        {
            return await items.Select(static row => row.Id)
                .ToListAsync(Ct);
        }
    }

    [Fact]
    public async Task ACancelledEnumerationCanBeRepeated()
    {
        await using var items = _partition.QueryAllCurrent<BulkItem>(Ct);
        using var cancel = new CancellationTokenSource();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(async () =>
        {
            await foreach (var _ in items.WithCancellation(cancel.Token))
            {
                await cancel.CancelAsync();
            }
        });
        Assert.Equal(expected: ItemCount, actual: await items.CountAsync(Ct));
    }

    private static void AssertDisposed(Func<object?> read)
    {
        var error = Assert.Throws<ObjectDisposedException>(read);
        Assert.Equal(expected: "The query result was disposed.", actual: error.Message);
    }

    private async Task Record(int firstId, int count)
    {
        using var changes = _partition.NewChangeSet();
        var items = Enumerable.Range(start: firstId, count: count)
            .Select(static id => new BulkItem(id, Text: "item", Payload: []));
        changes.RecordRange(items);
        await changes.Save(Ct);
    }
}

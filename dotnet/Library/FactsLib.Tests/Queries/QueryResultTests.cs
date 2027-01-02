using FactsLib.Native;

namespace FactsLib.Tests;

public sealed class QueryResultTests : IAsyncLifetime
{
    // More than two pages of 256.
    private const int ItemCount = 600;

    private readonly TempFolder _temp = new();
    private FactsEngine _engine = null!;
    private Partition _partition = null!;

    private string DatabasePath => _temp.PathOf("results.db");

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    public async ValueTask InitializeAsync()
    {
        var facts = new FactsBuilder();
        var years = facts.PartitionKey<Year>();
        facts.Kind<BulkItem>();
        _engine = await facts.Open($"Data Source={DatabasePath}", TestHandlers.Migrate, Ct);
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
    public async Task EnumeratingAgainDoesNotAskTheFilterAgain()
    {
        var accepted = Enumerable.Range(start: 1, ItemCount).ToHashSet();
        var kind = _engine.FindKind<BulkItem>();
        // The library itself checks this filter, since the engine cannot.
#pragma warning disable FL0013
        await using var items = _partition.QueryCurrent(kind.Filter(item => accepted.Contains(item.Id)), Ct);
#pragma warning restore FL0013
        var first = await items.ToListAsync(Ct);
        accepted.Clear();

        var again = await items.ToListAsync(Ct);

        Assert.Equal(expected: ItemCount - 1, actual: first.Count);
        Assert.Equal(expected: first, actual: again);
    }

    [Fact]
    public async Task SeveralEnumerationsAtOnceReadEveryRow()
    {
        await using var items = _partition.QueryAllCurrent<BulkItem>(Ct);
        var expected = Enumerable.Range(start: 0, ItemCount);

        Task<List<int>> Read() => ReadIds(items);
        var reading = Enumerable.Range(start: 0, count: 8)
            .Select(_ => Task.Run(Read, Ct));
        var all = await Task.WhenAll(reading);

        Assert.All(all, ids => Assert.Equal(expected, actual: ids));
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

    [Fact]
    public async Task APageThatWasCancelledIsReadAgain()
    {
        await using var items = _partition.QueryAllCurrent<BulkItem>(Ct);
        using var cancel = new CancellationTokenSource();
        using var writeLock = new WriteLock(DatabasePath);
        var saving = Task.Run(() => Record(firstId: ItemCount, count: 1), Ct);
        await Task.Delay(millisecondsDelay: 20, Ct);

        // The save holds the engine, so both wait for the first page, one of them behind the other.
        var cancelled = items.CountAsync(cancel.Token)
            .AsTask();
        var others = Enumerable.Range(start: 0, count: 8)
            .Select(_ => ReadIds(items))
            .ToArray();
        await cancel.CancelAsync();
        Assert.All(others, static other => Assert.False(other.IsCompleted));
        writeLock.Dispose();
        await saving;
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => cancelled);

        var expected = Enumerable.Range(start: 0, count: ItemCount + 1);
        foreach (var ids in await Task.WhenAll(others))
        {
            Assert.Equal(expected, actual: ids);
        }
    }

    [Fact]
    public async Task DisposingFreesThePagesOfAResultThatIsKept()
    {
        var items = _partition.QueryAllCurrent<BulkItem>(Ct);
        var row = await ReadWeakly(items);

        await items.DisposeAsync();

        for (var attempt = 0; row.IsAlive && attempt < 100; attempt++)
        {
            GC.Collect();
            GC.WaitForPendingFinalizers();
            await Task.Delay(millisecondsDelay: 10, Ct);
        }
        Assert.False(row.IsAlive);
        GC.KeepAlive(items);

        static async Task<WeakReference> ReadWeakly(QueryResult<Accessor<BulkItem>> items)
        {
            var row = await items.FirstAsync(Ct);
            return new WeakReference(row.RequireAlive().Page);
        }
    }

    [Fact]
    public void AQueryThatOpensAfterItWasDisposedIsClosed()
    {
        var kind = _partition.Engine.Schema.RequireKindByType(typeof(BulkItem));
        var code = NativeMethods.QueryCurrent(
            _partition.RequireHandle(),
            kind: kind.NativeId,
            filter: 0,
            query: out var query,
            out _);
        Assert.Equal(expected: FactsErrorCode.Ok, actual: code);
        var handle = new QueryHandle();
        handle.Dispose();

        Assert.Throws<ObjectDisposedException>(() => handle.Open(query));

        var closedAgain = NativeMethods.QueryClose(query, out _);
        Assert.Equal(expected: FactsErrorCode.InvalidHandle, actual: closedAgain);
    }

    private static void AssertDisposed(Func<object?> read)
    {
        var error = Assert.Throws<ObjectDisposedException>(read);
        Assert.Equal(expected: "The query result was disposed.", actual: error.Message);
    }

    private static async Task<List<int>> ReadIds(QueryResult<Accessor<BulkItem>> items)
    {
        return await items.Select(static row => row.Id)
            .ToListAsync(Ct);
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

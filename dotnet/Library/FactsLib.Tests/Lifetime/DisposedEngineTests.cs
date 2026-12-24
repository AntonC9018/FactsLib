using System.Runtime.CompilerServices;

namespace FactsLib.Tests;

/// <summary>Disposing an engine ends everything that came from it.</summary>
public sealed class DisposedEngineTests : IAsyncLifetime
{
    private readonly TempFolder _temp = new();
    private PartitionKey<Year> _years;
    private InputFolder _scans = null!;
    private FactsEngine _engine = null!;
    private Partition _partition = null!;

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    public async ValueTask InitializeAsync()
    {
        _engine = await OpenEngine();
        await _engine.Migrate(Ct);

        var options = new PartitionOptions
        {
            Mode = PartitionMode.Create,
            InputFolders =
            {
                [_scans] = _temp.CreateSubfolder("scans"),
            },
        };
        _partition = await _engine.OpenPartition(_years, new Year(2026), options, Ct);
        using var changes = _partition.NewChangeSet();
        changes.RecordRange([NewItem(0), NewItem(1), NewItem(2)]);
        await changes.Save(Ct);
    }

    public async ValueTask DisposeAsync()
    {
        await _engine.DisposeAsync();
        _temp.Dispose();
    }

    [Fact]
    public async Task AccessorsThrow()
    {
        await using var items = QueryItems();
        var row = await items.FirstAsync(Ct);
        var text = row.Text;
        var payload = row.Payload;
        await using var untypedItems = QueryUntypedItems();
        var untyped = await untypedItems.FirstAsync(Ct);
        var copy = row.GetValue();

        await _engine.DisposeAsync();

        AssertEnded(() => row.GetValue());
        AssertEnded(() => row.Id);
        AssertEnded(() => row.Text);
        AssertEnded(() => row.Equals(row));
        AssertEnded(() => row.GetHashCode());
        AssertEnded(() => row.ToString());
        AssertEnded(() => text.GetValue());
        AssertEnded(() => text.GetRawUtf8().Length);
        AssertEnded(() => $"{text}");
        AssertEnded(() => Hash.Of(text));
        AssertEnded(() => payload.GetRawBytes().Length);
        AssertEnded(() => Fingerprint.Of(payload));
        AssertEnded(() => untyped.Kind);
        AssertEnded(() => untyped.Equals(untyped));
        AssertEnded(() => untyped.ToString());
        Assert.Equal("item-0", copy.Text);
        Assert.Equal([0, 1, 2], copy.Payload);
    }

    [Fact]
    public async Task PartitionsQueriesAndChangeSetsThrow()
    {
        using var changes = _partition.NewChangeSet();
        changes.Record(NewItem(3));
        await using var query = QueryItems();

        await _engine.DisposeAsync();

        Assert.Throws<ObjectDisposedException>(() => _partition.NewChangeSet());
        await Assert.ThrowsAsync<ObjectDisposedException>(() => _partition.InputFile(_scans, "a.pdf", Ct));
        await Assert.ThrowsAsync<ObjectDisposedException>(async () => await query.FirstAsync(Ct));
        Assert.Throws<ObjectDisposedException>(() => changes.Record(NewItem(4)));
        Assert.Throws<ObjectDisposedException>(() => changes.Rescan([NewItem(4)]));
        Assert.Throws<ObjectDisposedException>(() => changes.Retract(BulkItem.NewKey(0)));
        await Assert.ThrowsAsync<ObjectDisposedException>(() => changes.Save(Ct));
        await _partition.DisposeAsync();
    }

    [Fact]
    public async Task ARunningQueryThrowsAtTheNextRow()
    {
        await using var items = QueryItems();
        await using var rows = items.GetAsyncEnumerator(Ct);
        Assert.True(await rows.MoveNextAsync());

        await _engine.DisposeAsync();

        await Assert.ThrowsAsync<ObjectDisposedException>(async () => await rows.MoveNextAsync());
    }

    [Fact]
    public async Task ARunningQueryThrowsAtTheNextRowWhenItsPartitionIsDisposed()
    {
        await using var typedItems = QueryItems();
        await using var typedRows = typedItems.GetAsyncEnumerator(Ct);
        Assert.True(await typedRows.MoveNextAsync());
        var typedFirst = typedRows.Current;

        await using var untypedItems = QueryUntypedItems();
        await using var untypedRows = untypedItems.GetAsyncEnumerator(Ct);
        Assert.True(await untypedRows.MoveNextAsync());
        var untypedFirst = untypedRows.Current;

        await _partition.DisposeAsync();

        await Assert.ThrowsAsync<ObjectDisposedException>(async () => await typedRows.MoveNextAsync());
        await Assert.ThrowsAsync<ObjectDisposedException>(async () => await untypedRows.MoveNextAsync());
        // Already-yielded results stay readable until the engine is disposed.
        Assert.Equal(expected: "item-0", actual: typedFirst.Text.GetValue());
        Assert.Equal(expected: "BulkItem", actual: untypedFirst.Kind.Name);
    }

    [Fact]
    public async Task UnusedPagesAreFreedWhileTheEngineIsOpen()
    {
        var page = await ReadPageAndForgetIt();
        await Garbage.WaitUntilCollected(page, Ct);
        Assert.False(_engine.NeedsMigration);
    }

    [Fact]
    public async Task ARunningReadIsNotDisturbed()
    {
        await using var items = QueryItems();
        var row = await items.FirstAsync(Ct);
        AssertReadableWhileDisposing(row.Text);
        AssertEnded(() => row.Text);
    }

    private void AssertReadableWhileDisposing(Accessor<string> text)
    {
        using var cell = text.GetCell();
        var utf8 = cell.GetText()
            .AsSpan();
        // The cell cannot live across an `await`.
        _engine.DisposeAsync()
            .AsTask()
            .Wait(Ct);
        GC.Collect();
        GC.WaitForPendingFinalizers();
        Assert.Equal("item-0"u8, utf8);
    }

    /// <summary>Each round disposes an engine while threads read, and while the garbage collector frees pages.</summary>
    [Fact]
    public async Task ReadsOnOtherThreadsFinishOrThrow()
    {
        for (var round = 0; round < 50; round++)
        {
            await using var engine = await OpenEngine();
            var options = new PartitionOptions();
            var partition = await engine.OpenPartition(_years, new Year(2026), options, Ct);
            using var started = new CountdownEvent(4);
            var readers = new Task[started.InitialCount];
            for (var i = 0; i < readers.Length; i++)
            {
                // Each has a page of its own, which nothing else refers to.
                var row = await ReadFirstAndForgetTheRest(partition);
                readers[i] = Task.Run(() => ReadUntilDisposed(row, started), Ct);
            }
            var collecting = Task.Run(() => CollectGarbageUntilDisposed(engine), Ct);
            started.Wait(Ct);

            await engine.DisposeAsync();

            var all = Task.WhenAll([.. readers, collecting]);
            await all.WaitAsync(TimeSpan.FromSeconds(30), Ct);
        }
    }

    private Task<FactsEngine> OpenEngine()
    {
        var facts = new FactsBuilder();
        _years = facts.PartitionKey<Year>();
        _scans = facts.InputFolder("scans");
        facts.Kind<BulkItem>();
        var path = _temp.PathOf("disposed.db");
        return facts.Open($"Data Source={path}", Ct);
    }

    private static void CollectGarbageUntilDisposed(FactsEngine engine)
    {
        while (!engine.Calls.IsClosed)
        {
            GC.Collect();
            GC.WaitForPendingFinalizers();
        }
    }

    private static void ReadUntilDisposed(Accessor<BulkItem> row, CountdownEvent started)
    {
        AssertFirstItem(row);
        started.Signal();
        try
        {
            while (true)
            {
                AssertFirstItem(row);
            }
        }
        catch (ObjectDisposedException)
        {
        }
    }

    private static void AssertFirstItem(Accessor<BulkItem> row)
    {
        var item = row.GetValue();
        Assert.Equal(expected: "item-0", actual: item.Text);
        Assert.Equal(expected: [0, 1, 2], actual: item.Payload);
    }

    private static BulkItem NewItem(int id)
    {
        byte[] payload = [(byte) id, 1, 2];
        return new BulkItem(id, $"item-{id}", payload);
    }

    private QueryResult<Accessor<BulkItem>> QueryItems() => _partition.QueryAllCurrent<BulkItem>(Ct);

    private QueryResult<Accessor> QueryUntypedItems()
    {
        var kind = new FactKind(_engine.Schema.RequireKindByType(typeof(BulkItem)));
        return _partition.QueryAllCurrent(kind, Ct);
    }

    private static ValueTask<Accessor<BulkItem>> ReadFirstAndForgetTheRest(Partition partition)
    {
#pragma warning disable FL0012 // Disposing the result would make the row unreadable, and keeping it would keep the page.
        var items = partition.QueryAllCurrent<BulkItem>(Ct);
#pragma warning restore FL0012
        return items.FirstAsync(Ct);
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private async Task<WeakReference> ReadPageAndForgetIt()
    {
        var row = await ReadFirstAndForgetTheRest(_partition);
        return new WeakReference(row.RequireAlive().Page);
    }

    private static void AssertEnded<T>(Func<T> read)
    {
        var error = Assert.Throws<ObjectDisposedException>(() => read());
        Assert.StartsWith(expectedStartString: "The engine was disposed.", actualString: error.Message);
    }
}

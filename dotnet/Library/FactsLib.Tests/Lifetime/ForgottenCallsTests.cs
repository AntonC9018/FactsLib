namespace FactsLib.Tests;

/// <summary>Disposing something stops the calls on it that the host did not await, and names them.</summary>
[Collection(typeof(WholeThreadPool))]
public sealed class ForgottenCallsTests : IAsyncLifetime
{
    private readonly TempFolder _temp = new();
    private PartitionKey<Year> _years;
    private InputFolder _scans = null!;
    private FactsEngine _engine = null!;
    private Partition _partition = null!;

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private string DatabasePath => _temp.PathOf("forgotten-calls.db");

    public async ValueTask InitializeAsync()
    {
        _engine = await OpenEngine();
        _partition = await OpenPartition(_engine);
    }

    public async ValueTask DisposeAsync()
    {
        await _engine.DisposeAsync();
        _temp.Dispose();
    }

    public enum Owner
    {
        Engine,
        Partition,
    }

    [Theory]
    [InlineData(Owner.Engine, "engine")]
    [InlineData(Owner.Partition, "partition")]
    public async Task ASaveInTheEngineIsRolledBack(Owner owner, string name)
    {
        using var changes = _partition.NewChangeSet();
        changes.Record(NewItem(0));
        Task<ChangeCounts> save;
        Task disposing;
        using (new WriteLock(DatabasePath))
        {
            save = await SaveInEngine(changes);
            disposing = Dispose(owner);
        }

        await AssertNotAwaited(
            disposing,
            $"`Save` was still running when the {name} was disposed. Did you forget to await it?");

        await Assert.ThrowsAsync<ObjectDisposedException>(() => save);
        Assert.Equal(expected: 0, actual: await CountSavedItems());
    }

    [Theory]
    [InlineData(Owner.Engine, "engine")]
    [InlineData(Owner.Partition, "partition")]
    public async Task ASaveThatDidNotReachTheEngineSavesNothing(Owner owner, string name)
    {
        using var changes = _partition.NewChangeSet();
        changes.Record(NewItem(0));

        Task<ChangeCounts> save;
        Task disposing;
        using (new BusyThreadPool())
        {
            save = changes.Save(Ct);
            disposing = Dispose(owner);
            Assert.False(save.IsCompleted);
            Assert.False(disposing.IsCompleted);
        }

        await AssertNotAwaited(
            disposing,
            $"`Save` was still running when the {name} was disposed. Did you forget to await it?");
        await Assert.ThrowsAsync<ObjectDisposedException>(() => save);
        Assert.Equal(expected: 0, actual: await CountSavedItems());
    }

    [Fact]
    public async Task AChangeSetStopsItsSaveInTheEngine()
    {
        var changes = _partition.NewChangeSet();
        changes.Record(NewItem(0));
        using var writeLock = new WriteLock(DatabasePath);
        var save = await SaveInEngine(changes);
        var unlocking = UnlockOnceDisposed(writeLock, changes);

        AssertSaveNotAwaited(changes);

        await unlocking;
        await Assert.ThrowsAsync<ObjectDisposedException>(() => save);
        // The change set was disposed anyway, and the engine still works.
        changes.Dispose();
        await _engine.DisposeAsync();
        Assert.Equal(expected: 0, actual: await CountSavedItems());
    }

    [Fact]
    public async Task AChangeSetStopsItsSaveThatDidNotReachTheEngine()
    {
        var changes = _partition.NewChangeSet();
        changes.Record(NewItem(0));

        Task<ChangeCounts> save;
        using (new BusyThreadPool())
        {
            save = changes.Save(Ct);
            AssertSaveNotAwaited(changes);
        }

        await Assert.ThrowsAsync<ObjectDisposedException>(() => save);
        await _engine.DisposeAsync();
        Assert.Equal(expected: 0, actual: await CountSavedItems());
    }

    [Fact]
    public async Task AChangeSetStopsPreparingItsFiles()
    {
        var changes = _partition.NewChangeSet();
        using var writeLock = new WriteLock(DatabasePath);
        var files = changes.GetFileSet(Ct)
            .AsTask();
        await Task.Delay(millisecondsDelay: 20, Ct);
        var unlocking = UnlockOnceDisposed(writeLock, changes);

        var error = Assert.Throws<InvalidOperationException>(changes.Dispose);

        Assert.Contains(expectedSubstring: "`GetFileSet`", actualString: error.Message);
        await unlocking;
        // SQLite does not stop waiting for a lock. If it waited already, the call still succeeds.
        var stopped = await Record.ExceptionAsync(() => files);
        Assert.True(stopped is null or ObjectDisposedException);
        await Assert.ThrowsAsync<ObjectDisposedException>(async () => await changes.GetFileSet(Ct));
    }

    [Fact]
    public void AChangeSetDisposedByTheFactsItRecordsThrows()
    {
        var changes = _partition.NewChangeSet();

        Assert.Throws<ObjectDisposedException>(() => changes.RecordRange(DisposeAndMakeFacts()));

        Assert.Throws<ObjectDisposedException>(() => changes.Record(NewItem(0)));
        return;

        IEnumerable<BulkItem> DisposeAndMakeFacts()
        {
            yield return NewItem(0);
            var error = Assert.Throws<InvalidOperationException>(changes.Dispose);
            Assert.Equal(
                expected: "`RecordRange` was still running when the change set was disposed.",
                actual: error.Message);
            yield return NewItem(1);
        }
    }

    [Fact]
    public async Task EveryCallIsNamedOnce()
    {
        using var changes = _partition.NewChangeSet();
        await using var items = _partition.QueryAllCurrent<BulkItem>(Ct);
        await using var rows = items.GetAsyncEnumerator(Ct);

        Task[] calls;
        Task disposing;
        using (new BusyThreadPool())
        {
            calls =
            [
                changes.Save(Ct),
                _partition.InputFile(_scans, "a.pdf", Ct),
                _partition.InputFile(_scans, "b.pdf", Ct),
                rows.MoveNextAsync()
                    .AsTask(),
                _engine.DeleteUnusedFiles(Ct),
                OpenPartition(_engine),
            ];
            disposing = Dispose(Owner.Engine);
        }

        await AssertNotAwaited(
            disposing,
            "`DeleteUnusedFiles`, `InputFile`, `OpenPartition`, `QueryAllCurrent`, `Save` were still running when the "
            + "engine was disposed. Did you forget to await them?");
        foreach (var call in calls)
        {
            await Assert.ThrowsAsync<ObjectDisposedException>(() => call);
        }
    }

    [Fact]
    public async Task DisposingAQueryResultWhileAPageIsReadIsReported()
    {
        var items = _partition.QueryAllCurrent<BulkItem>(Ct);
        await using var rows = items.GetAsyncEnumerator(Ct);
        Task reading;
        Task disposing;
        using (new BusyThreadPool())
        {
            reading = rows.MoveNextAsync()
                .AsTask();
            disposing = items.DisposeAsync()
                .AsTask();
        }

        await AssertNotAwaited(
            disposing,
            "`QueryAllCurrent` was still running when the query result was disposed. Did you forget to await it?");
        await Assert.ThrowsAsync<ObjectDisposedException>(() => reading);
        // The read ended for the partition too.
        await _partition.DisposeAsync();
    }

    [Fact]
    public async Task ACallCountsUntilItEndsEvenIfTheHostCancelledIt()
    {
        using var cancel = new CancellationTokenSource();
        using var started = new ManualResetEventSlim();
        using var release = new ManualResetEventSlim();
        var call = _partition.Calls.Run(
            name: "LongCall",
            () =>
            {
                started.Set();
                release.Wait(Ct);
                cancel.Token.ThrowIfCancellationRequested();
            },
            cancel.Token);
        started.Wait(Ct);
        await cancel.CancelAsync();

        var disposing = Dispose(Owner.Engine);
        Assert.False(disposing.IsCompleted);
        release.Set();

        await AssertNotAwaited(
            disposing,
            "`LongCall` was still running when the engine was disposed. Did you forget to await it?");
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => call);
    }

    [Fact]
    public async Task ACancelledCallThatWasAwaitedIsNoError()
    {
        using var changes = _partition.NewChangeSet();
        changes.Record(NewItem(0));
        using var cancel = new CancellationTokenSource();
        Task<ChangeCounts> save;
        using (new WriteLock(DatabasePath))
        {
            save = changes.Save(cancel.Token);
            await cancel.CancelAsync();
        }
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => save);

        await _partition.DisposeAsync();
        await _engine.DisposeAsync();
        Assert.Equal(expected: 0, actual: await CountSavedItems());
    }

    [Fact]
    public async Task ACallThatFinishedIsNoError()
    {
        using var changes = _partition.NewChangeSet();
        changes.Record(NewItem(0));
        var save = changes.Save(Ct);
        while (!save.IsCompleted)
        {
            await Task.Delay(millisecondsDelay: 1, Ct);
        }

        await _engine.DisposeAsync();

        Assert.Equal(expected: 1, actual: await CountSavedItems());
    }

    [Fact]
    public async Task OnlyTheFirstDisposeReportsTheCall()
    {
        using var changes = _partition.NewChangeSet();
        Task<ChangeCounts> save;
        Task disposing;
        using (new BusyThreadPool())
        {
            save = changes.Save(Ct);
            disposing = Dispose(Owner.Partition);
        }
        await Assert.ThrowsAsync<InvalidOperationException>(() => disposing);

        await _partition.DisposeAsync();
        await _engine.DisposeAsync();
        await Assert.ThrowsAsync<ObjectDisposedException>(() => save);
    }

    [Fact]
    public async Task ConcurrentDisposeWaitsUntilClosingFinishes()
    {
        using var started = new ManualResetEventSlim();
        using var release = new ManualResetEventSlim();
        var call = _partition.Calls.Run(
            name: "LongCall",
            () =>
            {
                started.Set();
                release.Wait(Ct);
            },
            Ct);
        Task first;
        Task second;
        try
        {
            started.Wait(Ct);

            first = _engine.DisposeAsync()
                .AsTask();
            second = _engine.DisposeAsync()
                .AsTask();
            Assert.False(first.IsCompleted);
            Assert.False(second.IsCompleted);
        }
        finally
        {
            release.Set();
        }

        await AssertNotAwaited(
            first,
            "`LongCall` was still running when the engine was disposed. Did you forget to await it?");
        await second;
        await call;
    }

    [Fact]
    public async Task DisposingNeedsNoThreadOfTheBusyPoolToStopCalls()
    {
        var handle = _engine.RequireHandle();
        Task call;
        Task disposing;
        using (new BusyThreadPool())
        {
            call = _partition.Calls.Run(name: "LongCall", static () => { }, Ct);
            disposing = Dispose(Owner.Engine);
            var closed = SpinWait.SpinUntil(() => handle.IsClosed, TimeSpan.FromSeconds(30));
            Assert.True(closed);
        }

        await AssertNotAwaited(
            disposing,
            "`LongCall` was still running when the engine was disposed. Did you forget to await it?");
        await Assert.ThrowsAsync<ObjectDisposedException>(() => call);
    }

    [Fact]
    public async Task CodeThatWritesAPartitionKeyCanDisposeTheEngine()
    {
        var facts = new FactsBuilder();
        var years = facts.PartitionKey<HookedYear>();
        facts.Kind<BulkItem>();
        var path = _temp.PathOf("hooked.db");
        var engine = await facts.Open($"Data Source={path}", TestHandlers.Migrate, Ct);
        var disposed = false;
        HookedYear.OnRead = () =>
        {
            var disposing = engine.DisposeAsync()
                .AsTask();
            disposed = disposing.Wait(TimeSpan.FromSeconds(30), Ct);
        };
        var options = new PartitionOptions
        {
            Mode = PartitionMode.Create,
        };

        var year = new HookedYear(2026);
        await Assert.ThrowsAsync<ObjectDisposedException>(() => engine.OpenPartition(years, year, options, Ct));

        HookedYear.OnRead = null;
        Assert.True(disposed);
    }

    [Fact]
    public async Task DisposingAPartitionRightAfterItsEngineNeverReportsTheSameCallAgain()
    {
        for (var round = 0; round < 1000; round++)
        {
            using var engineHandle = new StubOpenedHandle();
            using var partitionHandle = new StubOpenedHandle();
            var engineCalls = new RunningCalls(owner: "engine", engineHandle);
            var partitionCalls = new RunningCalls(owner: "partition", partitionHandle, engineCalls);
            var call = partitionCalls.Enter("LongCall");

            var disposingEngine = engineCalls.Close()
                .AsTask();
            while (!engineHandle.IsClosed)
            {
                Thread.Yield();
            }

            // Immediately close the partition as soon as the engine finishes closing, without an extra async hop.
            var closingPartition = Task.Run(
                () =>
                {
                    while (!disposingEngine.IsCompleted)
                    {
                        Thread.SpinWait(1);
                    }
                    return partitionCalls.Close()
                        .AsTask();
                },
                Ct);
            call.Dispose();

            await AssertNotAwaited(
                disposingEngine,
                "`LongCall` was still running when the engine was disposed. Did you forget to await it?");
            await closingPartition;
        }
    }

    [Fact]
    public async Task CallingAMethodOnADisposedPartitionDoesNotFailEngineDispose()
    {
        for (var round = 0; round < 500; round++)
        {
            using var engineHandle = new StubOpenedHandle();
            using var partitionHandle = new StubOpenedHandle();
            var engineCalls = new RunningCalls(owner: "engine", engineHandle);
            var partitionCalls = new RunningCalls(owner: "partition", partitionHandle, engineCalls);
            await partitionCalls.Close();

            using var started = new ManualResetEventSlim();
            var stop = false;
            var caller = Task.Run(
                () =>
                {
                    started.Set();
                    while (!Volatile.Read(ref stop))
                    {
                        try
                        {
                            using var ignored = partitionCalls.Enter("NewChangeSet");
                        }
                        catch (ObjectDisposedException)
                        {
                        }
                    }
                },
                Ct);
            started.Wait(Ct);
            try
            {
                await engineCalls.Close();
            }
            finally
            {
                Volatile.Write(location: ref stop, value: true);
                await caller;
            }
        }
    }

    [Fact]
    public async Task DisposingAChangeSetBeforeItsSaveReachesTheEngineLetsParentsDisposeCleanly()
    {
        var changes = _partition.NewChangeSet();
        changes.Record(NewItem(0));

        Task<ChangeCounts> save;
        ValueTask partitionDisposing;
        ValueTask engineDisposing;
        using (new BusyThreadPool())
        {
            save = changes.Save(Ct);
            AssertSaveNotAwaited(changes);

            // Outer `await using` disposes partition and engine right after ChangeSet.Dispose throws.
            partitionDisposing = _partition.DisposeAsync();
            engineDisposing = _engine.DisposeAsync();
        }

        await partitionDisposing;
        await engineDisposing;
        await Assert.ThrowsAsync<ObjectDisposedException>(() => save);
        Assert.Equal(expected: 0, actual: await CountSavedItems());
    }

    [Fact]
    public async Task DisposingAChangeSetWhileItsSaveRunsLetsParentsDisposeWithoutReportingSaveAgain()
    {
        var changes = _partition.NewChangeSet();
        changes.Record(NewItem(0));
        using var writeLock = new WriteLock(DatabasePath);
        var save = await SaveInEngine(changes);
        var unlocking = UnlockOnceDisposed(writeLock, changes);

        AssertSaveNotAwaited(changes);

        // Without awaiting `save` first, partition and engine must see no running save.
        await _partition.DisposeAsync();
        await _engine.DisposeAsync();

        await unlocking;
        await Assert.ThrowsAsync<ObjectDisposedException>(() => save);
        Assert.Equal(expected: 0, actual: await CountSavedItems());
    }

    [Fact]
    public async Task ConcurrentChangeSetDisposeWaitsUntilSaveStops()
    {
        var changes = _partition.NewChangeSet();
        changes.Record(NewItem(0));
        using var writeLock = new WriteLock(DatabasePath);
        var save = await SaveInEngine(changes);
        var unlocking = UnlockOnceDisposed(writeLock, changes);

        var first = Task.Run(() => Record.Exception(changes.Dispose), Ct);
        var second = Task.Run(() => Record.Exception(changes.Dispose), Ct);
        await Task.WhenAny(first, second);

        // Whichever returns first, the save must already have left the partition.
        await _partition.DisposeAsync();
        var errors = await Task.WhenAll(first, second);
        var error = Assert.Single(errors, static error => error is not null);
        Assert.IsType<InvalidOperationException>(error);
        await unlocking;
        await Assert.ThrowsAsync<ObjectDisposedException>(() => save);
        Assert.Equal(expected: 0, actual: await CountSavedItems());
    }

    [Fact]
    public async Task DisposingAChangeSetRightAfterItsPartitionNeverReportsSaveAgain()
    {
        for (var round = 0; round < 50; round++)
        {
            await using var engine = await OpenEngine();
            var partition = await OpenPartition(engine);
            var changes = partition.NewChangeSet();
            changes.Record(NewItem(0));

            Task<ChangeCounts> save;
            Task disposingPartition;
            using (new BusyThreadPool())
            {
                save = changes.Save(Ct);
                disposingPartition = partition.DisposeAsync()
                    .AsTask();
            }

            // Immediately dispose the change set as soon as partition disposal finishes, without awaiting save.
            var disposingChanges = Task.Run(
                () =>
                {
                    while (!disposingPartition.IsCompleted)
                    {
                        Thread.SpinWait(1);
                    }
                    changes.Dispose();
                },
                Ct);

            await AssertNotAwaited(
                disposingPartition,
                "`Save` was still running when the partition was disposed. Did you forget to await it?");
            await disposingChanges;
            await Assert.ThrowsAsync<ObjectDisposedException>(() => save);
        }
    }

    private sealed class StubOpenedHandle : Native.OpenedHandle
    {
        internal StubOpenedHandle() => SetHandle(1);

        protected override Native.FactsErrorCode CloseInEngine(nint id, out Native.NativeError error)
        {
            error = default;
            return Native.FactsErrorCode.Ok;
        }
    }

    /// <summary>Starts a save while the database is locked. After the delay it waits for the lock in the engine.</summary>
    private static async Task<Task<ChangeCounts>> SaveInEngine(ChangeSet changes)
    {
        var save = changes.Save(Ct);
        await Task.Delay(millisecondsDelay: 20, Ct);
        return save;
    }

    /// <summary>Disposing the change set waits for its save, so another thread has to unlock the database.</summary>
    private static Task UnlockOnceDisposed(WriteLock writeLock, ChangeSet changes)
    {
        return Task.Run(
            () =>
            {
                // Until it is disposed, it refuses this because of the running save.
                while (Record.Exception(() => changes.Record(NewItem(1))) is not ObjectDisposedException)
                {
                    Thread.Sleep(1);
                }
                writeLock.Dispose();
            },
            Ct);
    }

    private Task Dispose(Owner owner)
    {
        IAsyncDisposable disposed = owner == Owner.Engine ? _engine : _partition;
        return disposed.DisposeAsync()
            .AsTask();
    }

    private static async Task AssertNotAwaited(Task disposing, string message)
    {
        var error = await Assert.ThrowsAsync<InvalidOperationException>(() => disposing);
        Assert.Equal(expected: message, actual: error.Message);
    }

    private static void AssertSaveNotAwaited(ChangeSet changes)
    {
        var error = Assert.Throws<InvalidOperationException>(changes.Dispose);
        Assert.Equal(
            expected: "`Save` was still running when the change set was disposed. Did you forget to await it?",
            actual: error.Message);
    }

    /// <summary>Opens the database again, after the test disposed its engine or partition.</summary>
    private async Task<int> CountSavedItems()
    {
        await using var engine = await OpenEngine();
        await using var partition = await OpenPartition(engine);
        await using var items = partition.QueryAllCurrent<BulkItem>(Ct);
        return await items.CountAsync(Ct);
    }

    private Task<FactsEngine> OpenEngine()
    {
        var facts = new FactsBuilder();
        _years = facts.PartitionKey<Year>();
        _scans = facts.InputFolder("scans");
        facts.Kind<BulkItem>();
        return facts.Open($"Data Source={DatabasePath}", TestHandlers.Migrate, Ct);
    }

    private Task<Partition> OpenPartition(FactsEngine engine)
    {
        var options = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        return engine.OpenPartition(_years, new Year(2026), options, Ct);
    }

    private static BulkItem NewItem(int id) => new(id, $"item-{id}", Payload: []);
}

/// <summary>A partition key whose writer runs code of the host.</summary>
public sealed record HookedYear(int Value)
{
    internal static Action? OnRead { get; set; }

    public int Value
    {
        get
        {
            OnRead?.Invoke();
            return field;
        }
    } = Value;
}

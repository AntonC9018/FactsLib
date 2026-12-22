using FactsLib.Tests.Guide;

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

    public async ValueTask InitializeAsync()
    {
        _engine = await OpenEngine();
        await _engine.Migrate(Ct);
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
        var changes = _partition.NewChangeSet();
        RecordManyItems(changes);
        var save = changes.Save(Ct);
        await Task.Delay(millisecondsDelay: 20, Ct);

        var disposing = Dispose(owner);
        await AssertNotAwaited(
            disposing,
            $"`Save` was still running when the {name} was disposed. Did you forget to await it?");

        Assert.True(save.IsCompleted);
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
        RecordManyItems(changes);
        var save = changes.Save(Ct);
        await Task.Delay(millisecondsDelay: 20, Ct);

        AssertSaveNotAwaited(changes);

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
        await using var rows = _partition.QueryAllCurrent<BulkItem>(Ct)
            .GetAsyncEnumerator(Ct);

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
                _engine.Migrate(Ct),
                OpenPartition(_engine),
            ];
            disposing = Dispose(Owner.Engine);
        }

        await AssertNotAwaited(
            disposing,
            "`InputFile`, `Migrate`, `OpenPartition`, `QueryAllCurrent`, `Save` were still running when the engine "
            + "was disposed. Did you forget to await them?");
        foreach (var call in calls)
        {
            await Assert.ThrowsAsync<ObjectDisposedException>(() => call);
        }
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
        RecordManyItems(changes);
        using var cancel = new CancellationTokenSource();
        var save = changes.Save(cancel.Token);
        await cancel.CancelAsync();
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
    public async Task DisposingDoesNotDeadlockWhenEveryThreadPoolWorkerIsBusy()
    {
        var handle = _engine.RequireHandle();
        using var started = new ManualResetEventSlim();
        using var releaseOthers = new ManualResetEventSlim();

        ThreadPool.GetMinThreads(workerThreads: out var workers, completionPortThreads: out _);
        ThreadPool.GetMaxThreads(workerThreads: out var oldMaxWorkers, completionPortThreads: out var oldMaxIo);
        Assert.True(ThreadPool.SetMaxThreads(workerThreads: workers, completionPortThreads: oldMaxIo));
        var reserved = Thread.CurrentThread.IsThreadPoolThread ? 2 : 1;
        var others = Math.Max(0, workers - reserved);
        using var othersExited = new CountdownEvent(others);
        Task? call = null;
        Task? disposing = null;
        var callStarted = false;
        var allBusy = false;
        var disposedInTime = false;
        try
        {
            // Drive from a dedicated thread so synchronous Wait does not need a ThreadPool thread to time out.
            var driver = new Thread(() =>
            {
                call = _partition.Calls.Run(
                    name: "BlockedCall",
                    () =>
                    {
                        started.Set();
                        while (!handle.IsClosed)
                        {
                            Thread.Sleep(1);
                        }
                    },
                    Ct);
                callStarted = started.Wait(TimeSpan.FromSeconds(5), Ct);
                if (!callStarted)
                {
                    return;
                }

                using var othersStarted = new CountdownEvent(others);
                for (var i = 0; i < others; i++)
                {
                    ThreadPool.UnsafeQueueUserWorkItem(
                        _ =>
                        {
                            othersStarted.Signal();
                            releaseOthers.Wait();
                            othersExited.Signal();
                        },
                        state: null);
                }
                allBusy = othersStarted.Wait(TimeSpan.FromSeconds(5), Ct);
                if (!allBusy)
                {
                    return;
                }

                disposing = _engine.DisposeAsync()
                    .AsTask();
                try
                {
                    disposedInTime = disposing.Wait(TimeSpan.FromSeconds(2), Ct);
                }
                catch (AggregateException)
                {
                    disposedInTime = true;
                }
            });
            driver.Start();
            driver.Join();
        }
        finally
        {
            releaseOthers.Set();
            othersExited.Wait(TimeSpan.FromSeconds(5), Ct);
            Assert.True(ThreadPool.SetMaxThreads(workerThreads: oldMaxWorkers, completionPortThreads: oldMaxIo));
            if (call is not null)
            {
                await call;
            }
        }

        Assert.True(callStarted);
        Assert.True(allBusy);
        Assert.True(disposedInTime, "DisposeAsync deadlocked when every ThreadPool worker was busy.");
        await AssertNotAwaited(
            disposing!,
            "`BlockedCall` was still running when the engine was disposed. Did you forget to await it?");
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
        using (new BusyThreadPool())
        {
            save = changes.Save(Ct);
            AssertSaveNotAwaited(changes);

            // Outer `await using` disposes partition and engine right after ChangeSet.Dispose throws.
            var partitionDisposing = _partition.DisposeAsync();
            Assert.True(partitionDisposing.IsCompletedSuccessfully);
            var engineDisposing = _engine.DisposeAsync();
            Assert.True(engineDisposing.IsCompletedSuccessfully);
        }

        await Assert.ThrowsAsync<ObjectDisposedException>(() => save);
        Assert.Equal(expected: 0, actual: await CountSavedItems());
    }

    [Fact]
    public async Task DisposingAChangeSetWhileItsSaveRunsLetsParentsDisposeWithoutReportingSaveAgain()
    {
        var changes = _partition.NewChangeSet();
        RecordManyItems(changes);
        var save = changes.Save(Ct);
        await Task.Delay(millisecondsDelay: 20, Ct);

        AssertSaveNotAwaited(changes);

        // Without awaiting `save` first, partition and engine must see no running save.
        var partitionDisposing = _partition.DisposeAsync();
        Assert.True(partitionDisposing.IsCompletedSuccessfully);
        var engineDisposing = _engine.DisposeAsync();
        Assert.True(engineDisposing.IsCompletedSuccessfully);

        await Assert.ThrowsAsync<ObjectDisposedException>(() => save);
        Assert.Equal(expected: 0, actual: await CountSavedItems());
    }

    [Fact]
    public async Task ConcurrentChangeSetDisposeWaitsUntilSaveStops()
    {
        var changes = _partition.NewChangeSet();
        RecordManyItems(changes);
        var save = changes.Save(Ct);
        await Task.Delay(millisecondsDelay: 20, Ct);

        using var firstStarted = new ManualResetEventSlim();
        var first = Task.Run(
            () =>
            {
                firstStarted.Set();
                AssertSaveNotAwaited(changes);
            },
            Ct);
        firstStarted.Wait(Ct);
        // Give the first Dispose a moment to set `_disposed` and enter Monitor.Wait.
        await Task.Delay(millisecondsDelay: 2, Ct);

        changes.Dispose();

        // Once the concurrent second Dispose returns, Save must already have left the partition.
        var partitionDisposing = _partition.DisposeAsync();
        Assert.True(partitionDisposing.IsCompletedSuccessfully);
        await first;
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

        protected override void CloseInEngine(nint id)
        {
        }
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
        return await partition.QueryAllCurrent<BulkItem>(Ct)
            .CountAsync(Ct);
    }

    private Task<FactsEngine> OpenEngine()
    {
        var facts = new FactsBuilder();
        _years = facts.PartitionKey<Year>();
        _scans = facts.InputFolder("scans");
        facts.Kind<BulkItem>();
        var path = _temp.PathOf("forgotten-calls.db");
        return facts.Open($"Data Source={path}", Ct);
    }

    private Task<Partition> OpenPartition(FactsEngine engine)
    {
        var options = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        return engine.OpenPartition(_years, new Year(2026), options, Ct);
    }

    /// <summary>Saving them takes much longer than the delays in these tests.</summary>
    private static void RecordManyItems(ChangeSet changes)
    {
        var items = Enumerable.Range(start: 0, count: 100_000)
            .Select(NewItem);
        changes.RecordRange(items);
    }

    private static BulkItem NewItem(int id) => new(id, $"item-{id}", Payload: []);
}

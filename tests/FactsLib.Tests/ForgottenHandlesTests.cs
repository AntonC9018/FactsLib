using System.Runtime.CompilerServices;
using FactsLib.Native;
using FactsLib.Tests.Guide;

namespace FactsLib.Tests;

/// <summary>What is never disposed is closed once nothing refers to it.</summary>
public sealed class ForgottenHandlesTests : IDisposable
{
    private readonly TempFolder _temp = new();
    private PartitionKey<Year> _years;

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    public void Dispose() => _temp.Dispose();

    [Fact]
    public async Task AForgottenEngineIsClosed()
    {
        var forgotten = await OpenAndForgetEngine();
        await WaitUntilCollected(forgotten);

        var code = NativeMethods.Close(forgotten.Id, out _);
        Assert.Equal(expected: FactsErrorCode.InvalidHandle, actual: code);
    }

    [Fact]
    public async Task AForgottenPartitionIsClosed()
    {
        await using var engine = await OpenEngine();
        var forgotten = await OpenAndForgetPartition(engine);
        await WaitUntilCollected(forgotten);

        var code = NativeMethods.PartitionClose(forgotten.Id, out _);
        Assert.Equal(expected: FactsErrorCode.InvalidHandle, actual: code);
        Assert.False(engine.NeedsMigration);
    }

    [Fact]
    public async Task AChangeSetKeepsItsPartitionOpen()
    {
        await using var engine = await OpenEngine();
        using var changes = await OpenAndForgetPartitionOfChangeSet(engine);
        await CollectGarbage();

        changes.Record(new BulkItem(Id: 1, Text: "one", Payload: [1]));
        var counts = await changes.Save(Ct);
        Assert.Equal(expected: 1, actual: counts.Added);
    }

    [Fact]
    public async Task AQueryKeepsItsPartitionOpen()
    {
        await using var engine = await OpenEngine();
        await using var rows = await OpenAndForgetPartitionOfQuery(engine);
        Assert.True(await rows.MoveNextAsync());
        await CollectGarbage();

        // The next page is read from the engine.
        var count = 1;
        while (await rows.MoveNextAsync())
        {
            count++;
        }
        Assert.Equal(expected: 1000, actual: count);
    }

    private async Task<FactsEngine> OpenEngine()
    {
        var facts = new FactsBuilder();
        _years = facts.PartitionKey<Year>();
        facts.Kind<BulkItem>();
        var engine = await facts.Open($"Data Source={_temp.PathOf("forgotten.db")}", Ct);
        await engine.Migrate(Ct);
        return engine;
    }

    private Task<Partition> OpenPartition(FactsEngine engine)
    {
        var options = new PartitionOptions
        {
            Mode = PartitionMode.Create,
        };
        return engine.OpenPartition(_years, new Year(2026), options, Ct);
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private async Task<ForgottenHandle> OpenAndForgetEngine()
    {
        var engine = await OpenEngine();
        await OpenPartition(engine);
        return new ForgottenHandle(engine.RequireHandle());
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private async Task<ForgottenHandle> OpenAndForgetPartition(FactsEngine engine)
    {
        var partition = await OpenPartition(engine);
        return new ForgottenHandle(partition.RequireHandle());
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private async Task<ChangeSet> OpenAndForgetPartitionOfChangeSet(FactsEngine engine)
    {
        var partition = await OpenPartition(engine);
        return partition.NewChangeSet();
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private async Task<IAsyncEnumerator<Accessor<BulkItem>>> OpenAndForgetPartitionOfQuery(FactsEngine engine)
    {
        var partition = await OpenPartition(engine);
        using var changes = partition.NewChangeSet();
        var items = Enumerable.Range(start: 0, count: 1000)
            .Select(id => new BulkItem(id, Text: "item", Payload: []));
        changes.RecordRange(items);
        await changes.Save(Ct);
        return partition.QueryAllCurrent<BulkItem>(Ct)
            .GetAsyncEnumerator(Ct);
    }

    /// <summary>Threads that worked on the handle can refer to it for a moment longer.</summary>
    private static async Task WaitUntilCollected(ForgottenHandle handle)
    {
        var deadline = DateTime.UtcNow + TimeSpan.FromSeconds(30);
        while (handle.Reference.IsAlive)
        {
            Assert.True(DateTime.UtcNow < deadline, "Something still refers to the handle.");
            await CollectGarbage();
        }
    }

    private static async Task CollectGarbage()
    {
        // Leaves the stack of the finished method, which still refers to its locals in a debug build.
        await Task.Delay(millisecondsDelay: 10, Ct);
        GC.Collect();
        GC.WaitForPendingFinalizers();
    }

    private sealed class ForgottenHandle(OpenedHandle handle)
    {
        internal nint Id { get; } = handle.DangerousGetHandle();

        /// <summary>Alive until the handle was finalized.</summary>
        internal WeakReference Reference { get; } = new(handle, trackResurrection: true);
    }
}

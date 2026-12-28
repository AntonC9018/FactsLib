using FactsLib.Native;

namespace FactsLib;

/// <summary>Opens a query in the engine.</summary>
internal delegate FactsErrorCode OpenQuery(PartitionHandle partition, out nint query, out NativeError error);

/// <summary>A function of the engine that opens a query on the facts of a kind.</summary>
#pragma warning disable CR1000 // The engine decides the parameters.
internal delegate FactsErrorCode OpenFactQuery(
    PartitionHandle partition,
    NativeKindId kind,
    nint filter,
    out nint query,
    out NativeError error);
#pragma warning restore CR1000

/// <summary>A page of the results of a query, which are made when they are read.</summary>
/// <param name="Count">How many results there are.</param>
/// <param name="Read">Makes the result at an index.</param>
internal sealed record ResultPage<T>(uint Count, Func<uint, T> Read);

/// <summary>The pages of a query, read when they are needed and kept until this is disposed.</summary>
internal sealed class QueryPages<T> : IAsyncDisposable
{
    private const uint PageSize = 256;

    private readonly string _name;
    private readonly Partition _partition;
    private readonly OpenQuery _open;
    private readonly Func<NativeData, ResultPage<T>> _readPage;
    private readonly QueryHandle _handle = new();
    private readonly RunningCalls _calls;
    /// <summary>Guards the pages, so that several enumerations do not read the same one.</summary>
    private readonly SemaphoreSlim _gate = new(initialCount: 1);
    private List<ResultPage<T>> _pages = [];
    private bool _hasAll;

    /// <param name="name">The method that the host called.</param>
    /// <param name="partition">What the query reads. It must stay open to enumerate, but not to read results.</param>
    /// <param name="open">Opens the query in the engine.</param>
    /// <param name="readPage">Makes a page from its data.</param>
    internal QueryPages(string name, Partition partition, OpenQuery open, Func<NativeData, ResultPage<T>> readPage)
    {
        _name = name;
        _partition = partition;
        _open = open;
        _readPage = readPage;
        // Not below the partition, since results stay readable without it. So a call counts for both.
        _calls = new RunningCalls(owner: "query result", _handle, partition.Engine.Calls);
    }

    internal void ThrowIfClosed()
    {
        _partition.Calls.ThrowIfClosed();
        _calls.ThrowIfClosed();
    }

    /// <summary>Returns the page at <paramref name="index" />, or null after the last one.</summary>
    /// <param name="index">At most one after the last page that this returned.</param>
    /// <param name="ct">Stops reading the page. Another call can then read it.</param>
    internal async ValueTask<ResultPage<T>?> Get(int index, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        _partition.Calls.ThrowIfClosed();
        using var running = _calls.Enter(_name);
        await _gate.WaitAsync(ct)
            .ConfigureAwait(false);
        try
        {
            if (index < _pages.Count)
            {
                return _pages[index];
            }
            if (_hasAll)
            {
                return null;
            }

            var page = await _partition.Calls.Run(name: _name, () => Read(ct), ct)
                .ConfigureAwait(false);
            if (page is null)
            {
                _hasAll = true;
                return null;
            }
            _pages.Add(page);
            return page;
        }
        finally
        {
            _gate.Release();
        }
    }

    /// <summary>
    /// Ends the query and makes reading its facts an error. The memory of a page is freed once nothing refers to it.
    /// </summary>
    public async ValueTask DisposeAsync()
    {
        try
        {
            await _calls.Close()
                .ConfigureAwait(false);
        }
        finally
        {
            // No call uses them anymore, and the host may keep the result.
            _pages = [];
        }
    }

    /// <summary>Reads the next page, or returns null and closes the query if there is none.</summary>
    private ResultPage<T>? Read(CancellationToken ct)
    {
        _calls.ThrowIfClosed();
        if (_handle.IsInvalid)
        {
            Open();
        }

        using var cancel = NativeCancelScope.Create(ct);
        var code = NativeMethods.QueryNext(
            _handle,
            maxRows: PageSize,
            cancel.Handle,
            out var data,
            out var error);
        NativeCall.ThrowIfError(code, in error, ct);
        if (data == 0)
        {
            _handle.Dispose();
            return null;
        }
        return _readPage(new NativeData(data, _calls));
    }

    private void Open()
    {
        var code = _open(_partition.RequireHandle(), out var query, out var error);
        NativeCall.ThrowIfError(code, in error);
        _handle.Open(query);
    }
}

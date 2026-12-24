using FactsLib.Native;

namespace FactsLib;

/// <summary>A function of the engine that opens a query on the facts of a kind.</summary>
#pragma warning disable CR1000 // The engine decides the parameters.
internal delegate FactsErrorCode OpenQuery(
    PartitionHandle partition,
    NativeKindId kind,
    nint filter,
    out nint query,
    out NativeError error);
#pragma warning restore CR1000

/// <summary>The pages of a query, read when they are needed and kept until this is disposed.</summary>
internal sealed class QueryPages : IAsyncDisposable
{
    private const uint PageSize = 256;

    private readonly string _name;
    private readonly Partition _partition;
    private readonly OpenQuery _open;
    private readonly KindSchema _kind;
    private readonly FilterNode? _filter;
    private readonly QueryHandle _handle = new();
    private readonly RunningCalls _calls;
    /// <summary>Guards the pages, so that several enumerations do not read the same one.</summary>
    private readonly SemaphoreSlim _gate = new(initialCount: 1);
    private List<QueryPage> _pages = [];
    private bool _hasAll;

    /// <param name="name">The method that the host called.</param>
    /// <param name="partition">What the query reads. It must stay open to enumerate, but not to read results.</param>
    /// <param name="open">Opens the query in the engine.</param>
    /// <param name="kind">The kind of the facts.</param>
    /// <param name="filter">What the engine checks, or null for all facts of the kind.</param>
    internal QueryPages(string name, Partition partition, OpenQuery open, KindSchema kind, FilterNode? filter)
    {
        _name = name;
        _partition = partition;
        _open = open;
        _kind = kind;
        _filter = filter;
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
    internal async Task<QueryPage?> Get(int index, CancellationToken ct)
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
    private QueryPage? Read(CancellationToken ct)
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
        return new QueryPage(new NativeData(data, _calls), _kind);
    }

    private void Open()
    {
        nint filter = 0;
        if (_filter is not null)
        {
            filter = FilterCompiler.Compile(_partition.Engine.RequireHandle(), _kind, _filter);
        }
        try
        {
            var code = _open(
                _partition.RequireHandle(),
                kind: _kind.NativeId,
                filter: filter,
                query: out var query,
                out var error);
            NativeCall.ThrowIfError(code, in error);
            _handle.Open(query);
        }
        finally
        {
            if (filter != 0)
            {
                NativeMethods.FilterFree(filter);
            }
        }
    }
}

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
/// <param name="Filter">What the engine could not check of the result at an index. Null accepts every one.</param>
/// <param name="OnFirstUse">Runs the host's code when the first enumeration reaches the page.</param>
internal sealed record ResultPage<T>(
    uint Count,
    Func<uint, T> Read,
    Func<uint, bool>? Filter = null,
    Action? OnFirstUse = null)
{
    private Action? _onFirstUse = OnFirstUse;

    /// <summary>
    /// What the filter first said about each result. It can use objects that change, and enumerating again must return
    /// the same results.
    /// </summary>
    private readonly FilterAnswer[]? _answers = Filter is null ? null : new FilterAnswer[Count];

    /// <summary>
    /// Asks the filter, unless there is an answer. Enumerations at the same time can both ask, and then the first
    /// answer counts for both.
    /// </summary>
    internal bool IsAccepted(uint index)
    {
        if (_answers is null || Filter is null)
        {
            return true;
        }
        ref var saved = ref _answers[index];
        if (saved == FilterAnswer.None)
        {
            var answer = Filter(index) ? FilterAnswer.Accepted : FilterAnswer.Rejected;
            Interlocked.CompareExchange(location1: ref saved, value: answer, comparand: FilterAnswer.None);
        }
        var isAccepted = saved == FilterAnswer.Accepted;
        return isAccepted;
    }

    /// <summary>Enumerations at the same time can both reach a page first, and then one of them runs it.</summary>
    internal void Use()
    {
        var onFirstUse = Interlocked.Exchange(location1: ref _onFirstUse, value: null);
        onFirstUse?.Invoke();
    }

    private enum FilterAnswer
    {
        None = 0,
        Accepted,
        Rejected,
    }
}

/// <summary>The pages of a query, read when they are needed and kept until this is disposed.</summary>
internal sealed class QueryPages<T> : IAsyncDisposable
{
    private readonly string _name;
    private readonly Partition _partition;
    private readonly OpenQuery _open;
    private readonly Func<PageRequest, ResultPage<T>?> _readPage;
    private readonly QueryHandle _handle = new();
    private readonly RunningCalls _calls;
    /// <summary>Guards the pages, so that several enumerations do not read the same one.</summary>
    private readonly SemaphoreSlim _gate = new(initialCount: 1);
    private List<ResultPage<T>> _pages = [];
    private bool _hasAll;

    /// <param name="name">The method that the host called.</param>
    /// <param name="partition">What the query reads. It must stay open to enumerate, but not to read results.</param>
    /// <param name="open">Opens the query in the engine.</param>
    /// <param name="readPage">Reads the next page, or returns null after the last one.</param>
    internal QueryPages(
        string name,
        Partition partition,
        OpenQuery open,
        Func<PageRequest, ResultPage<T>?> readPage)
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
            // It can have been disposed while this waited.
            _calls.ThrowIfClosed();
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
        var request = new PageRequest(
            _handle,
            _calls,
            cancel.Handle,
            ct);
        var page = _readPage(request);
        if (page is null)
        {
            _handle.Dispose();
        }
        return page;
    }

    private void Open()
    {
        var code = _open(_partition.RequireHandle(), out var query, out var error);
        NativeCall.ThrowIfError(code, in error);
        _handle.Open(query);
    }
}

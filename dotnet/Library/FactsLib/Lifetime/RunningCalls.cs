using System.Runtime.InteropServices;
using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// Counts the calls that the host made on something it can dispose, from the moment it makes them. Disposing
/// can so refuse new calls, stop the running ones, and tell the host which of them it did not await.
/// </summary>
/// <param name="owner">What the calls are on, such as <c>engine</c>.</param>
/// <param name="handle">Closing it stops the calls that reached the engine and makes the others fail.</param>
/// <param name="parent">The calls of what the owner came from. Each call counts there too.</param>
/// <param name="closed">What to say about an owner that is closed.</param>
internal sealed class RunningCalls(
    string owner,
    OpenedHandle handle,
    RunningCalls? parent = null,
    string closed = "was disposed") : IDataOwner
{
    private readonly Lock _gate = new();
    private readonly Dictionary<string, int> _countByName = [];
    /// <summary>The calls that <see cref="Close" /> waits for, which are those that do not run the host's code.</summary>
    private int _waitedFor;
    private readonly TaskCompletionSource _idle = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private readonly TaskCompletionSource _handleClosed = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private volatile bool _closed;

    /// <summary>Whether the owner was disposed, but not whether what it came from was.</summary>
    internal bool IsClosed => _closed;

    public void ThrowIfClosed()
    {
        parent?.ThrowIfClosed();
        if (_closed)
        {
            throw NewDisposedException();
        }
    }

    /// <summary>Runs <paramref name="call" /> on another thread, and counts it until it ends.</summary>
    /// <param name="name">The method that the host called.</param>
    /// <param name="call">
    /// Works in the engine. It must not run the host's code, which could dispose the owner and wait for itself.
    /// </param>
    /// <param name="ct">Stops the call only if it did not start yet.</param>
    internal async Task<T> Run<T>(string name, Func<T> call, CancellationToken ct)
    {
        using var running = Enter(name);
        return await Task.Run(
                () =>
                {
                    // Otherwise a call that waited for a thread could still run before the handle is closed.
                    ThrowIfClosed();
                    return call();
                },
                ct)
            .ConfigureAwait(false);
    }

    /// <inheritdoc cref="Run{T}" />
    internal Task Run(string name, Action call, CancellationToken ct)
    {
        return Run<object?>(
            name,
            () =>
            {
                call();
                return null;
            },
            ct);
    }

    /// <summary>Counts a call until the result is disposed, which must happen before the host learns that it ended.</summary>
    /// <param name="name">The method that the host called.</param>
    /// <param name="runsHostCode">
    /// Whether the call runs the host's code. Closing does not wait for it then, since that code may be what closes.
    /// </param>
    internal RunningCall Enter(string name, bool runsHostCode = false)
    {
        // Checks every level first. A parent then counts a refused call only if the host closes this one at the same
        // moment, which is a mistake that the parent may report.
        ThrowIfClosed();
        Count(name, runsHostCode);
        return new RunningCall(this, name, runsHostCode);
    }

    private void Count(string name, bool runsHostCode)
    {
        parent?.Count(name, runsHostCode);
        lock (_gate)
        {
            if (!_closed)
            {
                CollectionsMarshal.GetValueRefOrAddDefault(_countByName, name, out _)++;
                _waitedFor += runsHostCode ? 0 : 1;
                return;
            }
        }
        parent?.Exit(name, runsHostCode);
        throw NewDisposedException();
    }

    internal void Exit(string name, bool runsHostCode)
    {
        bool idle;
        lock (_gate)
        {
            ref var count = ref CollectionsMarshal.GetValueRefOrNullRef(_countByName, name);
            count--;
            if (count == 0)
            {
                _countByName.Remove(name);
            }
            _waitedFor -= runsHostCode ? 0 : 1;
            idle = _closed && _waitedFor == 0;
        }
        // Leave every level before waking any waiter, so that no level reports a call that ended.
        parent?.Exit(name, runsHostCode);
        if (idle)
        {
            _idle.TrySetResult();
        }
    }

    /// <summary>
    /// Closes the handle, and returns after every call ended, except those that run the host's code. Throws if
    /// there were any calls or closing went wrong, but only to the first caller. Later ones just wait.
    /// </summary>
    /// <param name="throwCloseError">
    /// Whether to throw what went wrong when the handle was closed. Otherwise the caller must report it.
    /// </param>
    internal async ValueTask Close(bool throwCloseError = true)
    {
        string[]? running = null;
        var mustWait = false;
        lock (_gate)
        {
            if (!_closed)
            {
                _closed = true;
                running = [.. _countByName.Keys];
                mustWait = _waitedFor > 0;
            }
        }
        if (running is null)
        {
            await _handleClosed.Task
                .ConfigureAwait(false);
            return;
        }

        try
        {
            // Closing can save something, so it must not block the host's thread. If there are calls to stop, it
            // needs a thread of its own, since they can keep the whole thread pool busy.
            var options = mustWait ? TaskCreationOptions.LongRunning : TaskCreationOptions.None;
            await Task.Factory.StartNew(
                    handle.Dispose,
                    CancellationToken.None,
                    options,
                    TaskScheduler.Default)
                .ConfigureAwait(false);
            if (mustWait)
            {
                await _idle.Task
                    .ConfigureAwait(false);
            }
        }
        finally
        {
            _handleClosed.SetResult();
        }
        if (running.Length > 0)
        {
            throw NotAwaited(running, owner);
        }
        if (throwCloseError && handle.CloseError is { } error)
        {
            throw error;
        }
    }

    /// <summary>The error for disposing <paramref name="owner" /> while calls on it were running.</summary>
    internal static InvalidOperationException NotAwaited(string[] names, string owner)
    {
        Array.Sort(names, StringComparer.Ordinal);
        var list = string.Join(", ", names.Select(static name => $"`{name}`"));
        var (verb, pronoun) = names.Length == 1 ? ("was", "it") : ("were", "them");
        var message = $"{list} {verb} still running when the {owner} was disposed. Did you forget to await {pronoun}?";
        return new InvalidOperationException(message);
    }

    private ObjectDisposedException NewDisposedException()
    {
        var message = $"The {owner} {closed}.";
        return new ObjectDisposedException(objectName: null, message);
    }
}

/// <summary>A call counted by <see cref="RunningCalls" />, until it is disposed for the first time.</summary>
internal sealed class RunningCall(RunningCalls calls, string name, bool runsHostCode) : IDisposable
{
    private int _ended;

    public void Dispose()
    {
        var endedBefore = Interlocked.Exchange(location1: ref _ended, value: 1);
        if (endedBefore == 0)
        {
            calls.Exit(name, runsHostCode);
        }
    }
}

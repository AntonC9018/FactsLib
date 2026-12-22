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
internal sealed class RunningCalls(string owner, OpenedHandle handle, RunningCalls? parent = null)
{
    private readonly Lock _gate = new();
    private readonly Dictionary<string, int> _countByName = [];
    private readonly TaskCompletionSource _idle = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private TaskCompletionSource? _closing;
    private volatile bool _closed;

    /// <summary>Whether the owner was disposed, but not whether what it came from was.</summary>
    internal bool IsClosed => _closed;

    internal void ThrowIfClosed()
    {
        parent?.ThrowIfClosed();
        if (_closed)
        {
            throw NewDisposedException();
        }
    }

    /// <summary>Runs <paramref name="call" /> on another thread, and counts it until it ends.</summary>
    /// <param name="name">The method that the host called.</param>
    /// <param name="call">Works in the engine.</param>
    /// <param name="ct">Stops the call only if it did not start yet.</param>
    internal async Task<T> Run<T>(string name, Func<T> call, CancellationToken ct)
    {
        using var running = Enter(name);
        return await Task.Run(
                () =>
                {
                    // Otherwise a save that waited for a thread could still finish before the handle is closed.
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
    internal RunningCall Enter(string name)
    {
        ThrowIfClosed();
        var parentCall = parent?.Enter(name) ?? default;
        try
        {
            lock (_gate)
            {
                if (!_closed)
                {
                    CollectionsMarshal.GetValueRefOrAddDefault(_countByName, name, out _)++;
                    return new RunningCall(this, name);
                }
            }
        }
        catch
        {
            parentCall.Dispose();
            throw;
        }
        parentCall.Dispose();
        throw NewDisposedException();
    }

    internal void Exit(string name)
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
            idle = _closed && _countByName.Count == 0;
        }
        // Leave every level before waking any waiter, so neither parent nor child sees a finished call.
        parent?.Exit(name);
        if (idle)
        {
            _idle.TrySetResult();
        }
    }

    /// <summary>
    /// Closes the handle once, and returns after every call ended. Throws if there were any.
    /// </summary>
    internal ValueTask Close()
    {
        string[] running;
        TaskCompletionSource closing;
        lock (_gate)
        {
            if (_closed)
            {
                if (_closing is { Task.IsCompleted: false } inProgress)
                {
                    return new ValueTask(inProgress.Task);
                }
                return ValueTask.CompletedTask;
            }
            _closed = true;
            running = [.. _countByName.Keys];
            closing = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            _closing = closing;
        }
        if (running.Length == 0)
        {
            try
            {
                handle.Dispose();
            }
            finally
            {
                closing.TrySetResult();
            }
            return ValueTask.CompletedTask;
        }

        return CloseWithRunning(running, closing);
    }

    private async ValueTask CloseWithRunning(string[] running, TaskCompletionSource closing)
    {
        try
        {
            // Runs on a dedicated thread so a pool full of calls waiting to be stopped cannot deadlock.
            await Task.Factory.StartNew(
                    handle.Dispose,
                    CancellationToken.None,
                    TaskCreationOptions.LongRunning,
                    TaskScheduler.Default)
                .ConfigureAwait(false);
            await _idle.Task
                .ConfigureAwait(false);
        }
        finally
        {
            closing.TrySetResult();
        }
        throw NotAwaited(running, owner);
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
        var message = $"The {owner} was disposed.";
        return new ObjectDisposedException(objectName: null, message);
    }
}

/// <summary>A call counted by <see cref="RunningCalls" />.</summary>
internal readonly struct RunningCall(RunningCalls? calls, string name) : IDisposable
{
    public void Dispose() => calls?.Exit(name);
}

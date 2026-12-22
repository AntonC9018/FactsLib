namespace FactsLib.Tests;

/// <summary>
/// Keeps every thread of the pool busy until it is disposed, so that calls which the host makes do not reach the
/// engine. Only for tests in <see cref="WholeThreadPool" />.
/// </summary>
internal sealed class BusyThreadPool : IDisposable
{
    private readonly ManualResetEventSlim _released = new();
    private readonly int _oldMaxWorkers;
    private readonly int _oldMaxCompletionPorts;

    public BusyThreadPool()
    {
        ThreadPool.GetMinThreads(workerThreads: out var workers, completionPortThreads: out _);
        ThreadPool.GetMaxThreads(workerThreads: out _oldMaxWorkers, completionPortThreads: out _oldMaxCompletionPorts);
        Assert.True(ThreadPool.SetMaxThreads(workerThreads: workers, completionPortThreads: _oldMaxCompletionPorts));

        try
        {
            // This thread can be one of the pool.
            var others = Thread.CurrentThread.IsThreadPoolThread ? workers - 1 : workers;
            var started = 0;
            for (var i = 0; i < others; i++)
            {
                ThreadPool.UnsafeQueueUserWorkItem(
                    _ =>
                    {
                        Interlocked.Increment(ref started);
                        _released.Wait();
                    },
                    state: null);
            }
            var allBusy = SpinWait.SpinUntil(
                () =>
                {
                    var current = Volatile.Read(ref started);
                    return current == others;
                },
                TimeSpan.FromSeconds(30));
            Assert.True(allBusy);
        }
        catch
        {
            Dispose();
            throw;
        }
    }

    // Threads can still be leaving the event, so it is not disposed.
    public void Dispose()
    {
        _released.Set();
        Assert.True(ThreadPool.SetMaxThreads(workerThreads: _oldMaxWorkers, completionPortThreads: _oldMaxCompletionPorts));
    }
}

/// <summary>Tests that run alone, since they change the thread pool of the process.</summary>
[CollectionDefinition(DisableParallelization = true)]
public sealed class WholeThreadPool;

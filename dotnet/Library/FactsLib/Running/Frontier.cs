using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// The jobs of a rule that must run, as they were when it was opened. Each claim leaves out those that no longer need
/// to.
/// </summary>
public sealed class Frontier<TInputs, TOutput> : IAsyncDisposable where TInputs : notnull
{
    private readonly FrontierState _state;
    private readonly Rule<TInputs, TOutput> _rule;

    internal Frontier(FrontierState state, Rule<TInputs, TOutput> rule)
    {
        _state = state;
        _rule = rule;
    }

    /// <summary>How far the rule is. Jobs count once their chunk has ended.</summary>
    public RuleProgress RuleProgress => _state.RuleProgress;

    /// <summary>The last chunk that was claimed, or null before the first.</summary>
    public ChunkProgress? ChunkProgress => _state.ChunkProgress;

    /// <summary>Claims the next jobs, or returns <c>null</c> if none are left. The last chunk must have ended.</summary>
    public async Task<ClaimedChunk<TInputs, TOutput>?> Claim(int maxJobs, CancellationToken ct)
    {
        var chunk = await _state.Claim(maxJobs, nameof(Claim), ct)
            .ConfigureAwait(false);
        if (chunk is null)
        {
            return null;
        }
        return _rule.Wrap(chunk);
    }

    /// <summary>Closes the frontier. A chunk claimed from it stays open.</summary>
    /// <exception cref="InvalidOperationException">A claim was not awaited. The frontier is closed anyway.</exception>
    public ValueTask DisposeAsync() => _state.DisposeAsync();
}

/// <summary>The jobs of a rule without classes, as <see cref="Frontier{TInputs, TOutput}" />.</summary>
public sealed class Frontier : IAsyncDisposable
{
    private readonly FrontierState _state;

    internal Frontier(FrontierState state)
    {
        _state = state;
    }

    /// <inheritdoc cref="Frontier{TInputs, TOutput}.RuleProgress" />
    public RuleProgress RuleProgress => _state.RuleProgress;

    /// <inheritdoc cref="Frontier{TInputs, TOutput}.ChunkProgress" />
    public ChunkProgress? ChunkProgress => _state.ChunkProgress;

    /// <inheritdoc cref="Frontier{TInputs, TOutput}.Claim" />
    public async Task<ClaimedChunk?> Claim(int maxJobs, CancellationToken ct)
    {
        var chunk = await _state.Claim(maxJobs, nameof(Claim), ct)
            .ConfigureAwait(false);
        if (chunk is null)
        {
            return null;
        }
        return new ClaimedChunk(chunk);
    }

    /// <inheritdoc cref="Frontier{TInputs, TOutput}.DisposeAsync" />
    public ValueTask DisposeAsync() => _state.DisposeAsync();
}

/// <summary>An open frontier in the engine.</summary>
internal sealed class FrontierState : IAsyncDisposable
{
    private readonly FrontierHandle _handle;
    private readonly RunningCalls _calls;
    /// <summary>It is replaced and never changed, because another thread can read it at any time.</summary>
    private volatile Progress _progress;
    /// <summary>One thread can claim a chunk as soon as another saved the last one.</summary>
    private readonly Lock _progressLock = new();
    /// <summary>How many of the jobs at the start the claims went through.</summary>
    private long _passedJobs;

    internal FrontierState(FrontierHandle handle, RuleSchema rule, Run run, JobCounts atStart)
    {
        _handle = handle;
        _calls = new RunningCalls(owner: "frontier", handle, run.Calls);
        var atStartOfRule = new RuleProgress(rule.Rule, atStart: atStart, soFar: default);
        _progress = new Progress(atStartOfRule, Chunk: null);
        Rule = rule;
        Run = run;
    }

    internal RuleSchema Rule { get; }

    internal Run Run { get; }

    internal RuleProgress RuleProgress => _progress.Rule;

    internal ChunkProgress? ChunkProgress => _progress.Chunk;

    private sealed record Progress(RuleProgress Rule, ChunkProgress? Chunk);

    /// <param name="maxJobs">The most jobs to claim.</param>
    /// <param name="call">The method that the host called.</param>
    /// <param name="ct">Stops the claim.</param>
    internal async Task<ChunkState?> Claim(int maxJobs, string call, CancellationToken ct)
    {
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(maxJobs);
        Run.ThrowIfChunkWasLost();
        ct.ThrowIfCancellationRequested();
        return await _calls.Run(call, () => ClaimInEngine(maxJobs, ct), ct)
            .ConfigureAwait(false);
    }

    private ChunkState? ClaimInEngine(int maxJobs, CancellationToken ct)
    {
        using var cancel = NativeCancelScope.Create(ct);
#pragma warning disable CA2000 // The chunk keeps the jobs, which are freed once nothing refers to them.
        var code = NativeMethods.FrontierClaim(
            _handle,
            maxJobs: (uint) maxJobs,
            cancel.Handle,
            out var chunkHandle,
            out var jobs,
            out var error);
#pragma warning restore CA2000
        NativeCall.ThrowIfError(code, in error, ct);
        if (jobs.IsInvalid)
        {
            jobs.Dispose();
            chunkHandle.Dispose();
            return null;
        }
        var chunk = new ChunkState(chunkHandle, jobs, this);
        ChunkStarted(jobCount: chunk.Jobs.Length, maxJobs: maxJobs);
        Run.ChunkStarted(chunk);
        return chunk;
    }

    private void ChunkStarted(int jobCount, int maxJobs)
    {
        lock (_progressLock)
        {
            // Claims also go through the jobs that a lookup makes fail.
            var counts = RuleProgress.AtStart;
            _passedJobs += maxJobs;
            var jobsLeft = Math.Max(0, (long) counts.ToRun + counts.SeveralFound - _passedJobs);
            var chunksLeft = (jobsLeft + maxJobs - 1) / maxJobs;
            var number = (ChunkProgress?.Number ?? 0) + 1;
            var chunk = new ChunkProgress(number: number, jobCount: jobCount, chunksLeft: (int) chunksLeft);
            _progress = new Progress(RuleProgress, chunk);
        }
    }

    internal void ChunkEnded(JobResults results)
    {
        lock (_progressLock)
        {
            _progress = new Progress(RuleProgress.With(results), ChunkProgress);
        }
    }

    public ValueTask DisposeAsync() => _calls.Close();
}

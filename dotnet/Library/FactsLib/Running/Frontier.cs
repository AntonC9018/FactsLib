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
internal sealed class FrontierState(FrontierHandle handle, RuleSchema rule, Run run) : IAsyncDisposable
{
    private readonly RunningCalls _calls = new(owner: "frontier", handle, run.Calls);

    /// <param name="maxJobs">The most jobs to claim.</param>
    /// <param name="call">The method that the host called.</param>
    /// <param name="ct">Stops the claim.</param>
    internal async Task<ChunkState?> Claim(int maxJobs, string call, CancellationToken ct)
    {
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(maxJobs);
        run.ThrowIfChunkWasLost();
        ct.ThrowIfCancellationRequested();
        return await _calls.Run(call, () => ClaimInEngine(maxJobs, ct), ct)
            .ConfigureAwait(false);
    }

    private ChunkState? ClaimInEngine(int maxJobs, CancellationToken ct)
    {
        using var cancel = NativeCancelScope.Create(ct);
#pragma warning disable CA2000 // The chunk keeps the jobs, which are freed once nothing refers to them.
        var code = NativeMethods.FrontierClaim(
            handle,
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
        var chunk = new ChunkState(chunkHandle, jobs, rule, run);
        run.ChunkStarted(chunk);
        return chunk;
    }

    public ValueTask DisposeAsync() => _calls.Close();
}

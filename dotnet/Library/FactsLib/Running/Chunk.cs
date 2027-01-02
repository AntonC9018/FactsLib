using System.Text;
using FactsLib.Generated;
using FactsLib.Native;

namespace FactsLib;

/// <summary>Jobs of one rule whose results are saved together. They can run in parallel.</summary>
public abstract class Chunk<TInputs, TOutput> where TInputs : notnull
{
    private protected ChunkState State { get; }

    private protected Chunk(ChunkState state, OutputsShape<TOutput> shape)
    {
        State = state;
        Jobs = Array.ConvertAll(state.Jobs, job => new Job<TInputs, TOutput>(job, shape));
    }

    /// <summary>The jobs to run.</summary>
    public IReadOnlyList<Job<TInputs, TOutput>> Jobs { get; }
}

/// <summary>
/// A chunk that the host claimed itself. Disposing it without <see cref="Finish" /> saves the results so far, and
/// cancels the other jobs.
/// </summary>
public sealed class ClaimedChunk<TInputs, TOutput> : Chunk<TInputs, TOutput>, IAsyncDisposable where TInputs : notnull
{
    internal ClaimedChunk(ChunkState state, OutputsShape<TOutput> shape)
        : base(state, shape)
    {
    }

    /// <summary>
    /// Saves the results and failures of the jobs in one transaction, and ends the chunk. A job that reported neither
    /// counts as failed. A result is rejected, so not saved, if something that its job depends on changed since it
    /// was claimed. Such a job can be claimed again from a new frontier, unless that changed back. If this throws,
    /// nothing was saved, and it can be called again.
    /// </summary>
    public Task Finish(CancellationToken ct) => State.Finish(nameof(Finish), ct);

    /// <summary>
    /// Ends the chunk. If saving fails, this does not throw, so that an exception that ended the chunk is not lost.
    /// Instead, the run then refuses everything else, and disposing it throws unless one of its calls did.
    /// </summary>
    /// <exception cref="InvalidOperationException"><see cref="Finish" /> was not awaited.</exception>
    public ValueTask DisposeAsync() => State.DisposeAsync();
}

/// <summary>Jobs of a rule without classes, as <see cref="Chunk{TInputs, TOutput}" />.</summary>
public abstract class Chunk
{
    private protected ChunkState State { get; }

    private protected Chunk(ChunkState state)
    {
        State = state;
        Jobs = Array.ConvertAll(state.Jobs, static job => new Job(job));
    }

    /// <summary>The jobs to run.</summary>
    public IReadOnlyList<Job> Jobs { get; }
}

/// <summary>Claimed jobs of a rule without classes, as <see cref="ClaimedChunk{TInputs, TOutput}" />.</summary>
public sealed class ClaimedChunk : Chunk, IAsyncDisposable
{
    internal ClaimedChunk(ChunkState state)
        : base(state)
    {
    }

    /// <inheritdoc cref="ClaimedChunk{TInputs, TOutput}.Finish" />
    public Task Finish(CancellationToken ct) => State.Finish(nameof(Finish), ct);

    /// <inheritdoc cref="ClaimedChunk{TInputs, TOutput}.DisposeAsync" />
    public ValueTask DisposeAsync() => State.DisposeAsync();
}

/// <summary>An open chunk in the engine, and what its jobs read.</summary>
internal sealed class ChunkState : IAsyncDisposable
{
    private readonly ChunkHandle _handle;
    private readonly RunningCalls _calls;
    private readonly RuleSchema _rule;
    private readonly Run _run;
    private readonly FrontierState _frontier;
    private readonly ClaimedJobsHandle _jobs;
    /// <summary>What the jobs read, by input.</summary>
    private readonly DataPage[] _pages;
    /// <summary>1 once the frontier was told the results.</summary>
    private int _resultsCounted;

    internal ChunkState(ChunkHandle handle, ClaimedJobsHandle jobs, FrontierState frontier)
    {
        var (rule, run) = (frontier.Rule, frontier.Run);
        _frontier = frontier;
        _handle = handle;
        _calls = new RunningCalls(owner: "chunk", handle, run.Calls, closed: "has ended");
        _rule = rule;
        _run = run;
        _jobs = jobs;
        var code = NativeMethods.ClaimedJobsFacts(jobs, out var facts);
        NativeCall.ThrowIfErrorCode(code);
        var data = new NativeData(facts, owner: _calls, memory: jobs);
        _pages = new DataPage[rule.Inputs.Count];
        for (var input = 0; input < _pages.Length; input++)
        {
            var kind = rule.Inputs[input].Kind;
            _pages[input] = new DataPage(data, rowSet: (uint) input, kind);
        }
        Jobs = CreateJobs();
    }

    internal JobState[] Jobs { get; }

    /// <summary>Why the results could not be saved when the chunk was disposed.</summary>
    internal Exception? SaveError => _handle.CloseError;

    private JobState[] CreateJobs()
    {
        var code = NativeMethods.ClaimedJobsCount(_jobs, out var count);
        NativeCall.ThrowIfErrorCode(code);
        var jobs = new JobState[count];
        for (uint job = 0; job < count; job++)
        {
            code = NativeMethods.JobAttempt(_jobs, job, out var id);
            NativeCall.ThrowIfErrorCode(code);
            var attempt = new Attempt(id, _run.Id, _rule.Name);
            jobs[job] = new JobState(this, job, attempt);
        }
        return jobs;
    }

    /// <summary>Finds the fact that a job reads for an input, or returns null if a lookup found nothing.</summary>
    internal RowLocation? FindInput(uint job, InputSchema input)
    {
        if (input.IsSet)
        {
            var message = $"Input '{input.Name}' is a set, but was read as one fact.";
            throw new EngineBugException(message);
        }
        if (CountInput(job, input) == 0)
        {
            return null;
        }
        return GetInputRow(job, input, index: 0);
    }

    /// <summary>Counts the facts that a job reads for an input.</summary>
    internal int CountInput(uint job, InputSchema input)
    {
        if (!ReferenceEquals(objA: input.Rule, objB: _rule))
        {
            var message = $"Input '{input.Name}' belongs to rule '{input.Rule.Name}', not '{_rule.Name}'.";
            throw new ArgumentException(message);
        }
        _calls.ThrowIfClosed();
        var code = NativeMethods.InputCount(_jobs, job: job, input: input.NativeId, count: out var count);
        NativeCall.ThrowIfErrorCode(code);
        return checked((int) count);
    }

    /// <summary>Finds a fact that a job reads for an input.</summary>
    internal RowLocation GetInputRow(uint job, InputSchema input, int index)
    {
        _calls.ThrowIfClosed();
        var code = NativeMethods.InputRow(
            _jobs,
            job: job,
            input: input.NativeId,
            index: (uint) index,
            row: out var row);
        NativeCall.ThrowIfErrorCode(code);
        return new RowLocation(_pages[row.RowSet], row.Row);
    }

    internal InputSchema RequireInput(string name) => _rule.RequireInput(name);

    internal delegate void ResultWriter<TResult>(FactBatch batch, TResult result)
        where TResult : allows ref struct;

    internal void Complete<TResult>(AttemptId attempt, TResult result, ResultWriter<TResult> write)
        where TResult : allows ref struct
    {
        _calls.ThrowIfClosed();
        var engine = _run.Engine;
        NativeCall.ThrowIfError(
            NativeMethods.BatchCreate(engine.RequireHandle(), out var batch, out var error),
            in error);
        try
        {
            write(new FactBatch(batch, engine.Schema), result);
            _calls.ThrowIfClosed();
            NativeCall.ThrowIfError(NativeMethods.Complete(_handle, attempt, batch, out error), in error);
        }
        finally
        {
            NativeMethods.BatchFree(batch);
        }
    }

    internal unsafe void Fail(AttemptId attempt, string message, string details)
    {
        _calls.ThrowIfClosed();
        // Unlike a fact, this may lose what is not valid Unicode. Otherwise such an error would hide the failure.
        var messageBytes = Encoding.UTF8.GetBytes(message);
        var detailsBytes = Encoding.UTF8.GetBytes(details);
        fixed (byte* messagePtr = messageBytes, detailsPtr = detailsBytes)
        {
            var code = NativeMethods.Fail(
                _handle,
                attempt,
                message: NativeText.FromBytes(messagePtr, messageBytes.Length),
                details: NativeText.FromBytes(detailsPtr, detailsBytes.Length),
                out var error);
            NativeCall.ThrowIfError(code, in error);
        }
    }

    internal FactFileWriter CreateFile(AttemptId attempt, string name)
    {
        ArgumentException.ThrowIfNullOrEmpty(name);
        using var running = _calls.Enter(nameof(CreateFile));
        var writer = FileCalls.CreateFile(name, Create);
        return new FactFileWriter(writer, _calls, _run.Engine.Schema, _calls.ThrowIfClosed);

        FactsErrorCode Create(NativeText nameText, out FileWriterHandle created, out NativeError error) =>
            NativeMethods.JobCreateFile(_handle, attempt, nameText, out created, out error);
    }

    internal async Task<FactFile> CopyFile(AttemptId attempt, FactFile file, string name, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(file);
        ArgumentException.ThrowIfNullOrEmpty(name);
        ct.ThrowIfCancellationRequested();
        return await _calls.Run(nameof(CopyFile), CopySync, ct)
            .ConfigureAwait(false);

        FactFile CopySync()
        {
            using var cancel = NativeCancelScope.Create(ct);
            var stop = cancel.Handle;
            var code = FileCalls.CopyFile(file, name, Copy, out var writer, out var error);
            using (writer)
            {
                NativeCall.ThrowIfError(code, in error, ct);
                return writer.Complete(_run.Engine.Schema);
            }

            FactsErrorCode Copy(
                in NativeFileValue source,
                NativeText nameText,
                out FileWriterHandle copied,
                out NativeError copyError)
            {
                return NativeMethods.JobCopyFile(
                    _handle,
                    attempt,
                    in source,
                    nameText,
                    stop,
                    out copied,
                    out copyError);
            }
        }
    }

    /// <param name="call">The method that the host called.</param>
    /// <param name="ct">Stops the call only if it did not start yet.</param>
    internal async Task Finish(string call, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        await _calls.Run(call, _handle.Finish, ct)
            .ConfigureAwait(false);
        await DisposeAsync()
            .ConfigureAwait(false);
    }

    private void CountResults()
    {
        var countedBefore = Interlocked.Exchange(location1: ref _resultsCounted, value: 1);
        if (countedBefore == 0)
        {
            _frontier.ChunkEnded(_handle.Results);
        }
    }

    public async ValueTask DisposeAsync()
    {
        try
        {
            await _calls.Close(throwCloseError: false)
                .ConfigureAwait(false);
        }
        finally
        {
            // It can be disposed again after it has ended.
            if (SaveError is null)
            {
                _run.ChunkEnded(this);
                CountResults();
            }
        }
    }
}

using System.Runtime.CompilerServices;
using FactsLib.Generated;

namespace FactsLib;

// Each overload takes the same thing in a different form, so CR1001 does not apply.
#pragma warning disable CR1001

/// <summary>One piece of work. Its first result or failure is final.</summary>
public sealed class Job<TInputs, TOutput> where TInputs : notnull
{
    private readonly JobState _state;
    private readonly OutputsShape<TOutput> _shape;

    internal Job(JobState state, OutputsShape<TOutput> shape)
    {
        _state = state;
        _shape = shape;
    }

    /// <summary>What the job reads. The members of <typeparamref name="TInputs" /> are generated.</summary>
    public Inputs<TInputs> Inputs => new(_state);

    /// <summary>This try of the job.</summary>
    public Attempt Attempt => _state.Attempt;

    /// <summary>
    /// Reads an input in place, until the chunk ends. Use <see cref="TryGetInput" /> for one that a job can run without.
    /// </summary>
    public Accessor<TFact> GetInput<TFact>(InputId<TInputs, TFact> input) where TFact : notnull =>
        _state.GetInput<TFact>(InputSchema.Require(input));

    /// <summary>Reads an input in place, until the chunk ends, unless the lookup found nothing.</summary>
    public bool TryGetInput<TFact>(InputId<TInputs, TFact> input, out Accessor<TFact> fact) where TFact : notnull
    {
        var found = _state.FindInput<TFact>(InputSchema.Require(input));
        fact = found.GetValueOrDefault();
        return found is not null;
    }

    /// <summary>Reads the facts of a set lookup in place, until the chunk ends.</summary>
    public FactCollection<TFact> GetInputSet<TFact>(InputSetId<TInputs, TFact> input) where TFact : notnull =>
        _state.GetInputSet<TFact>(InputSchema.Require(input));

    /// <summary>Creates a file that the result of this job can have. Many threads can create files at once.</summary>
    /// <param name="name">
    /// The name, which can have folders, such as <c>pages/1.png</c>. It must be allowed on every system. A job can use
    /// a name only once, ignoring case.
    /// </param>
    /// <remarks>
    /// The file is deleted later if the result is not saved, or does not have it. Like
    /// <see cref="File.Create(string)" />, this only waits for the disk. If the chunk is just being finished, it waits
    /// for that, and then fails.
    /// </remarks>
    /// <exception cref="ArgumentException">A system does not allow the name, or this job has used it.</exception>
    /// <exception cref="InvalidOperationException">
    /// The job has a result or a failure already, or its rule outputs no kind with a file.
    /// </exception>
    /// <exception cref="EngineFileException">The file could not be created.</exception>
    public FactFileWriter CreateFile(string name) => _state.CreateFile(name);

    /// <summary>
    /// Copies the file of a fact, so that the result of this job can have it. Where the file system can, the copy shares
    /// its content with the original.
    /// </summary>
    /// <param name="file">The file to copy, usually of a fact that the job reads.</param>
    /// <param name="name">The name of the copy, as for <see cref="CreateFile" />.</param>
    /// <param name="ct">Stops copying. Only on Linux can this stop in the middle of a file.</param>
    /// <inheritdoc cref="CreateFile" path="/remarks" />
    /// <inheritdoc cref="CreateFile" path="/exception[@cref='T:System.ArgumentException']" />
    /// <inheritdoc cref="CreateFile" path="/exception[@cref='T:System.InvalidOperationException']" />
    /// <exception cref="InputFileException">The partition was opened without a path for the input folder.</exception>
    /// <exception cref="EngineFileException">
    /// The file could not be copied, or does not have the content that was recorded.
    /// </exception>
    public Task<FactFile> CopyFile(FactFile file, string name, CancellationToken ct) =>
        _state.CopyFile(file, name, ct);

    /// <summary>Reports the whole result of the job.</summary>
    [OverloadResolutionPriority(1)]
    public void Complete(TOutput output)
    {
        _state.Complete(
            new TypedResult(output, _shape),
            static (batch, result) => result.Shape.Write(result.Output, new OutputsWriter(batch)));
    }

    /// <summary>
    /// Reports the whole result of the job as facts of the kinds that the rule outputs, which can have extra
    /// properties.
    /// </summary>
    public void Complete(params ReadOnlySpan<Fact> facts) => _state.CompleteWithFacts(facts);

    /// <summary>Reports that the job failed.</summary>
    public void Fail(Exception exception) => _state.Fail(exception);

    /// <summary>Reports that the job failed.</summary>
    public void Fail(string message, Exception? exception = null) => _state.Fail(message, exception);

    private readonly record struct TypedResult(TOutput Output, OutputsShape<TOutput> Shape);
}

/// <summary>One piece of work of a rule without classes. Its first result or failure is final.</summary>
public sealed class Job
{
    private readonly JobState _state;

    internal Job(JobState state)
    {
        _state = state;
    }

    /// <summary>This try of the job.</summary>
    public Attempt Attempt => _state.Attempt;

    /// <inheritdoc cref="Job{TInputs, TOutput}.GetInput" />
    public Accessor GetInput(InputId input)
    {
        return _state.GetInputRow(InputSchema.Require(input))
            .ToFact();
    }

    /// <inheritdoc cref="Job{TInputs, TOutput}.TryGetInput" />
    public bool TryGetInput(InputId input, out Accessor fact)
    {
        var row = _state.FindInputRow(InputSchema.Require(input));
        fact = row?.ToFact() ?? default;
        return row is not null;
    }

    /// <inheritdoc cref="Job{TInputs, TOutput}.GetInputSet" />
    public FactCollection GetInputSet(InputSetId input)
    {
        var rows = _state.GetInputRows(InputSchema.Require(input));
        return new FactCollection(rows);
    }

    /// <inheritdoc cref="Job{TInputs, TOutput}.CreateFile" />
    public FactFileWriter CreateFile(string name) => _state.CreateFile(name);

    /// <inheritdoc cref="Job{TInputs, TOutput}.CopyFile" />
    public Task<FactFile> CopyFile(FactFile file, string name, CancellationToken ct) =>
        _state.CopyFile(file, name, ct);

    /// <summary>Reports the whole result of the job: facts of the kinds that the rule outputs.</summary>
    public void Complete(params ReadOnlySpan<Fact> facts) => _state.CompleteWithFacts(facts);

    /// <summary>Reports that the job failed.</summary>
    public void Fail(Exception exception) => _state.Fail(exception);

    /// <summary>Reports that the job failed.</summary>
    public void Fail(string message, Exception? exception = null) => _state.Fail(message, exception);
}

/// <summary>
/// What a job reads. The source generator adds a property for each member of <typeparamref name="TInputs" />.
/// </summary>
public readonly struct Inputs<TInputs> where TInputs : notnull
{
    private readonly JobInputs? _job;

    internal Inputs(JobInputs job)
    {
        _job = job;
    }

    internal Accessor<TFact> Get<TFact>(string name) where TFact : notnull
    {
        var job = RequireJob();
        return job.GetInput<TFact>(job.RequireInput(name));
    }

    /// <summary>Returns null if the lookup found nothing.</summary>
    internal Accessor<TFact>? Find<TFact>(string name) where TFact : notnull
    {
        var job = RequireJob();
        return job.FindInput<TFact>(job.RequireInput(name));
    }

    internal FactCollection<TFact> GetSet<TFact>(string name) where TFact : notnull
    {
        var job = RequireJob();
        return job.GetInputSet<TFact>(job.RequireInput(name));
    }

    private JobInputs RequireJob()
    {
        if (_job is null)
        {
            throw new InvalidOperationException("The inputs are not initialized.");
        }
        return _job;
    }
}

/// <summary>What a job reads.</summary>
internal abstract class JobInputs
{
    internal abstract InputSchema RequireInput(string name);

    /// <summary>Returns null if a lookup found nothing.</summary>
    internal abstract RowLocation? FindInputRow(InputSchema input);

    internal abstract InputRows GetInputRows(InputSchema input);

    internal FactCollection<TFact> GetInputSet<TFact>(InputSchema input) where TFact : notnull =>
        new(GetInputRows(input));

    internal RowLocation GetInputRow(InputSchema input)
    {
        if (FindInputRow(input) is { } row)
        {
            return row;
        }
        var message = $"The job found nothing for its input '{input.Name}'. Use TryGetInput if it can run without.";
        throw new InvalidOperationException(message);
    }

    internal Accessor<TFact>? FindInput<TFact>(InputSchema input) where TFact : notnull
    {
        return FindInputRow(input)
            ?.ToFact<TFact>();
    }

    internal Accessor<TFact> GetInput<TFact>(InputSchema input) where TFact : notnull
    {
        return GetInputRow(input)
            .ToFact<TFact>();
    }
}

/// <summary>A job of an open chunk.</summary>
internal sealed class JobState(ChunkState chunk, uint index, Attempt attempt) : JobInputs
{
    internal Attempt Attempt { get; } = attempt;

    internal override InputSchema RequireInput(string name) => chunk.RequireInput(name);

    internal override RowLocation? FindInputRow(InputSchema input) => chunk.FindInput(index, input);

    internal override InputRows GetInputRows(InputSchema input) => new(chunk, index, input);

    internal FactFileWriter CreateFile(string name) => chunk.CreateFile(Attempt.Id, name);

    internal Task<FactFile> CopyFile(FactFile file, string name, CancellationToken ct) =>
        chunk.CopyFile(Attempt.Id, file, name, ct);

    internal void Complete<TResult>(TResult result, ChunkState.ResultWriter<TResult> write)
        where TResult : allows ref struct =>
        chunk.Complete(Attempt.Id, result, write);

    internal void CompleteWithFacts(ReadOnlySpan<Fact> facts) =>
        Complete(facts, static (batch, items) => batch.AddFacts(items));

    internal void Fail(Exception exception)
    {
        ArgumentNullException.ThrowIfNull(exception);
        Fail(exception.Message, exception);
    }

    internal void Fail(string message, Exception? exception)
    {
        ArgumentNullException.ThrowIfNull(message);
        chunk.Fail(Attempt.Id, message: message, details: exception?.ToString() ?? string.Empty);
    }
}

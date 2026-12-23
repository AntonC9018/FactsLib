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

    /// <summary>Reads an input in place, until the chunk ends.</summary>
    public Accessor<TFact> GetInput<TFact>(InputId<TInputs, TFact> input) where TFact : notnull =>
        _state.GetInput<TFact>(input);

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

    /// <summary>Reads an input in place, until the chunk ends.</summary>
    public Accessor GetInput(InputId input)
    {
        var row = _state.GetInputRow(input);
        return new Accessor(row.Page, row.Row);
    }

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
    private readonly JobState? _job;

    internal Inputs(JobState job)
    {
        _job = job;
    }

    internal Accessor<TFact> Get<TFact>(string name) where TFact : notnull
    {
        if (_job is null)
        {
            throw new InvalidOperationException("The inputs are not initialized.");
        }
        return _job.GetInput<TFact>(_job.RequireInput(name));
    }
}

/// <summary>A job of an open chunk.</summary>
internal sealed class JobState(ChunkState chunk, uint index, Attempt attempt)
{
    internal Attempt Attempt { get; } = attempt;

    internal InputId RequireInput(string name) => new(chunk.RequireInput(name));

    internal RowLocation GetInputRow(InputId input)
    {
        if (input.Schema is null)
        {
            throw new ArgumentException(message: "The InputId is not initialized.", paramName: nameof(input));
        }
        return chunk.GetInput(index, input.Schema);
    }

    internal Accessor<TFact> GetInput<TFact>(InputId input) where TFact : notnull
    {
        var row = GetInputRow(input);
        return new Accessor<TFact>(row.Page, row: row.Row, property: default, AccessorKind.Fact);
    }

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

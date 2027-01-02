using FactsLib.Generated;

namespace FactsLib;

/// <summary>A declared rule of any type.</summary>
public interface IRule
{
    /// <summary>The saved name of the rule.</summary>
    string Name { get; }

    /// <summary>The version of the code that does the work.</summary>
    ImplementationVersion Version { get; }

    /// <summary>Also keeps others from implementing the interface.</summary>
    internal RuleSchema Schema { get; }
}

/// <summary>A declared rule, whose jobs read a <typeparamref name="TInputs" /> and make a <typeparamref name="TOutput" />.</summary>
public sealed class Rule<TInputs, TOutput> : IRule where TInputs : notnull
{
    private readonly OutputsShape<TOutput> _shape;

    internal Rule(RuleSchema schema, OutputsShape<TOutput> shape)
    {
        Schema = schema;
        schema.Rule = this;
        _shape = shape;
    }

    /// <inheritdoc />
    public string Name => Schema.Name;

    /// <inheritdoc />
    public ImplementationVersion Version => Schema.Version;

    internal RuleSchema Schema { get; }

    RuleSchema IRule.Schema => Schema;

    /// <summary>Joins the rule with the code that runs its jobs, for <see cref="Run.ExecuteAll" />.</summary>
    /// <param name="function">Runs the jobs of one chunk.</param>
    /// <param name="chunkSize">
    /// The most jobs in a chunk. Results are saved once for each chunk, so a crash costs at most this much work.
    /// </param>
    public RuleCode RunWith(Func<Chunk<TInputs, TOutput>, CancellationToken, Task> function, int chunkSize)
    {
        ArgumentNullException.ThrowIfNull(function);
        return new RuleCode(
            Schema,
            chunkSize,
            (state, ct) =>
            {
                var chunk = Wrap(state);
                return function(chunk, ct);
            });
    }

    internal ClaimedChunk<TInputs, TOutput> Wrap(ChunkState chunk) => new(chunk, _shape);
}

/// <summary>A declared rule without classes for its inputs and outputs.</summary>
public sealed class Rule : IRule
{
    internal Rule(RuleSchema schema)
    {
        Schema = schema;
        schema.Rule = this;
    }

    /// <inheritdoc />
    public string Name => Schema.Name;

    /// <inheritdoc />
    public ImplementationVersion Version => Schema.Version;

    internal RuleSchema Schema { get; }

    RuleSchema IRule.Schema => Schema;

    /// <inheritdoc cref="Rule{TInputs, TOutput}.RunWith" />
    public RuleCode RunWith(Func<Chunk, CancellationToken, Task> function, int chunkSize)
    {
        ArgumentNullException.ThrowIfNull(function);
        return new RuleCode(
            Schema,
            chunkSize,
            (state, ct) =>
            {
                var chunk = new ClaimedChunk(state);
                return function(chunk, ct);
            });
    }
}

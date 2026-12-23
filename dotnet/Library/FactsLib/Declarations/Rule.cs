using System.Linq.Expressions;
using FactsLib.Generated;

namespace FactsLib;

/// <summary>A declared rule of any type.</summary>
public interface IRule
{
    /// <summary>The saved name of the rule.</summary>
    string Name { get; }

    /// <summary>The version of the code that does the work.</summary>
    int Version { get; }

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
        _shape = shape;
    }

    /// <inheritdoc />
    public string Name => Schema.Name;

    /// <inheritdoc />
    public int Version => Schema.Version;

    internal RuleSchema Schema { get; }

    RuleSchema IRule.Schema => Schema;

    /// <summary>Gives the rule one job for each current fact of a kind, which the job reads as this input.</summary>
    public Anchor<TInputs, TFact> Anchor<TFact>(Expression<Func<TInputs, TFact>> input) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(input);
        if (input.Body is not MemberExpression { Expression: ParameterExpression } member)
        {
            var message = $"'{input}' must name a member of {typeof(TInputs).Name}, such as `i => i.Page`.";
            throw new ArgumentException(message: message, paramName: nameof(input));
        }
        var kind = Schema.OwnerSchema.RequireKindByType(typeof(TFact));
        var anchor = Schema.AddAnchor(member.Member.Name, kind);
        return new Anchor<TInputs, TFact>(anchor);
    }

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
    }

    /// <inheritdoc />
    public string Name => Schema.Name;

    /// <inheritdoc />
    public int Version => Schema.Version;

    internal RuleSchema Schema { get; }

    RuleSchema IRule.Schema => Schema;

    /// <summary>Gives the rule one job for each current fact of <paramref name="kind" />, which the job reads.</summary>
    /// <param name="input">The saved name of the input.</param>
    /// <param name="kind">The kind of the facts.</param>
    public Anchor Anchor(string input, FactKind kind)
    {
        ArgumentException.ThrowIfNullOrEmpty(input);
        var anchor = Schema.AddAnchor(input, kind.RequireSchema());
        return new Anchor(anchor);
    }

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

/// <summary>The input whose facts decide which jobs a rule has.</summary>
public sealed class Anchor<TInputs, TFact> where TInputs : notnull where TFact : notnull
{
    internal Anchor(InputSchema input)
    {
        Input = new InputId<TInputs, TFact>(input);
    }

    /// <summary>Reads the input in a job.</summary>
    public InputId<TInputs, TFact> Input { get; }
}

/// <summary>The input whose facts decide which jobs a rule without classes has.</summary>
public sealed class Anchor
{
    internal Anchor(InputSchema input)
    {
        Input = new InputId(input);
    }

    /// <summary>Reads the input in a job.</summary>
    public InputId Input { get; }
}

/// <summary>An input of a rule.</summary>
public readonly record struct InputId
{
    internal readonly InputSchema? Schema;

    internal InputId(InputSchema? schema)
    {
        Schema = schema;
    }

    /// <summary>The saved name of the input.</summary>
    public string Name => Schema?.Name ?? string.Empty;
}

/// <summary>An input of a rule with the inputs <typeparamref name="TInputs" />, which reads a <typeparamref name="TFact" />.</summary>
public readonly record struct InputId<TInputs, TFact> where TInputs : notnull where TFact : notnull
{
    internal readonly InputSchema? Schema;

    internal InputId(InputSchema? schema)
    {
        Schema = schema;
    }

    /// <summary>The saved name of the input.</summary>
    public string Name => Schema?.Name ?? string.Empty;

    /// <summary>Converts to an untyped <see cref="InputId" />.</summary>
    public static implicit operator InputId(InputId<TInputs, TFact> input) => new(input.Schema);
}

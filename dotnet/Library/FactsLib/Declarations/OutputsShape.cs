using System.ComponentModel;
using FactsLib.Native;

namespace FactsLib.Generated;

/// <summary>The kinds in the output type of a rule. Used only by generated code.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public abstract class OutputsShape<TOutput>
{
    internal static OutputsShape<TOutput>? Registered { get; private set; }

    /// <summary>Registers the generated shape for <typeparamref name="TOutput" />.</summary>
    public static void Register(OutputsShape<TOutput> shape)
    {
        ArgumentNullException.ThrowIfNull(shape);
        Registered = shape;
    }

    /// <summary>Declares the kinds, and how many facts of each there are.</summary>
    public abstract void Declare(OutputsBuilder outputs);

    /// <summary>Writes the facts of a result to <paramref name="target" />.</summary>
    public abstract void Write(TOutput value, OutputsWriter target);
}

/// <summary>Used only by generated code.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public sealed class OutputsBuilder
{
    private readonly SchemaModel _schema;
    private readonly List<RuleOutput> _outputs = [];

    internal OutputsBuilder(SchemaModel schema)
    {
        _schema = schema;
    }

    internal IReadOnlyList<RuleOutput> Outputs => _outputs;

    /// <summary>Adds a kind with exactly one fact in each result.</summary>
    public void AddOne<TFact>() where TFact : notnull => Add<TFact>(FactsCardinality.One);

    /// <summary>Adds a kind with one fact or none in each result.</summary>
    public void AddOptional<TFact>() where TFact : notnull => Add<TFact>(FactsCardinality.Optional);

    /// <summary>Adds a kind with any number of facts in each result.</summary>
    public void AddMany<TFact>() where TFact : notnull => Add<TFact>(FactsCardinality.Many);

    private void Add<TFact>(FactsCardinality cardinality)
    {
        var kind = _schema.RequireKindByType(typeof(TFact));
        _outputs.Add(new RuleOutput(kind, cardinality));
    }
}

/// <summary>Used only by generated code.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public readonly ref struct OutputsWriter
{
    private readonly FactBatch _batch;

    internal OutputsWriter(FactBatch batch)
    {
        _batch = batch;
    }

    /// <summary>Writes a fact.</summary>
    public void AddOne<TFact>(TFact fact) where TFact : notnull => _batch.AddObject(fact);

    // They differ in how the type says that a fact is missing.
#pragma warning disable CR1001
    /// <summary>Writes a fact, unless it is <c>null</c>.</summary>
    public void AddOptional<TFact>(TFact? fact) where TFact : class
    {
        if (fact is not null)
        {
            _batch.AddObject(fact);
        }
    }

    /// <summary>Writes a fact, unless it is <c>null</c>.</summary>
    public void AddOptional<TFact>(TFact? fact) where TFact : struct
    {
        if (fact is { } value)
        {
            _batch.AddObject(value);
        }
    }
#pragma warning restore CR1001

    /// <summary>Writes any number of facts.</summary>
    public void AddMany<TFact>(TFact[] facts) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(facts);
        _batch.AddObjects<TFact>(facts.AsSpan());
    }
}

internal sealed class OneOutput<TFact> : OutputsShape<TFact> where TFact : notnull
{
    public override void Declare(OutputsBuilder outputs) => outputs.AddOne<TFact>();

    public override void Write(TFact value, OutputsWriter target) => target.AddOne(value);
}

internal sealed class OptionalClassOutput<TFact> : OutputsShape<TFact?> where TFact : class
{
    public override void Declare(OutputsBuilder outputs) => outputs.AddOptional<TFact>();

    public override void Write(TFact? value, OutputsWriter target) => target.AddOptional(value);
}

internal sealed class OptionalStructOutput<TFact> : OutputsShape<TFact?> where TFact : struct
{
    public override void Declare(OutputsBuilder outputs) => outputs.AddOptional<TFact>();

    public override void Write(TFact? value, OutputsWriter target) => target.AddOptional(value);
}

internal sealed class ManyOutput<TFact> : OutputsShape<TFact[]> where TFact : notnull
{
    public override void Declare(OutputsBuilder outputs) => outputs.AddMany<TFact>();

    public override void Write(TFact[] value, OutputsWriter target) => target.AddMany(value);
}

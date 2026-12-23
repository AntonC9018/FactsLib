using FactsLib.Generated;
using FactsLib.Native;

namespace FactsLib;

/// <summary>A rule whose inputs are known. Next say what its jobs make.</summary>
public sealed class RuleOutputsBuilder<TInputs> where TInputs : notnull
{
    private readonly SchemaModel _schema;

    internal RuleOutputsBuilder(SchemaModel schema)
    {
        _schema = schema;
    }

    /// <summary>
    /// Each job makes exactly one fact, or an instance of a type whose members are facts, nullable facts and
    /// arrays of facts. The kinds must be declared already.
    /// </summary>
    public RuleOutputsBuilder<TInputs, TOutput> Producing<TOutput>() where TOutput : notnull
    {
        if (_schema.TryGetKindByType(typeof(TOutput), out _))
        {
            return With(new OneOutput<TOutput>());
        }
        if (OutputsShape<TOutput>.Registered is { } shape)
        {
            return With(shape);
        }
        var message = $"'{typeof(TOutput).FullName}' is neither a declared fact kind nor an internal or public type whose members are facts. Declare the fact kinds before the rules that output them.";
        throw new InvalidOperationException(message);
    }

    // The two have the same constraints apart from class and struct, which do not make them different to C#. So one
    // has a parameter that nobody passes.
#pragma warning disable CR1001
    /// <summary>Each job makes one fact or none, which is <c>null</c>.</summary>
    public RuleOutputsBuilder<TInputs, TFact?> ProducingOptional<TFact>() where TFact : class =>
        With(new OptionalClassOutput<TFact>());

    /// <summary>Each job makes one fact or none, which is <c>null</c>.</summary>
    /// <param name="unused">Do not pass it.</param>
    public RuleOutputsBuilder<TInputs, TFact?> ProducingOptional<TFact>(TFact? unused = null) where TFact : struct
    {
        if (unused is not null)
        {
            throw new ArgumentException(message: "This parameter must not be passed.", paramName: nameof(unused));
        }
        return With(new OptionalStructOutput<TFact>());
    }
#pragma warning restore CR1001

    /// <summary>Each job makes any number of facts, also none.</summary>
    public RuleOutputsBuilder<TInputs, TFact[]> ProducingMany<TFact>() where TFact : notnull =>
        With(new ManyOutput<TFact>());

    private RuleOutputsBuilder<TInputs, TOutput> With<TOutput>(OutputsShape<TOutput> shape) => new(_schema, shape);
}

/// <summary>A rule whose inputs and outputs are known. Only its name and version are missing.</summary>
public sealed class RuleOutputsBuilder<TInputs, TOutput> where TInputs : notnull
{
    private readonly SchemaModel _schema;
    private readonly OutputsShape<TOutput> _shape;

    internal RuleOutputsBuilder(SchemaModel schema, OutputsShape<TOutput> shape)
    {
        _schema = schema;
        _shape = shape;
    }

    /// <summary>Declares the rule. Then declare where each of its inputs comes from.</summary>
    /// <param name="name">The saved name of the rule.</param>
    /// <param name="version">
    /// The version of the code that does the work, at least 1. When the code changes, raise it to run all jobs again.
    /// </param>
    public RuleBuilder<TInputs, TOutput> Create(string name, int version)
    {
        var outputs = new OutputsBuilder(_schema);
        _shape.Declare(outputs);
        var inputs = GetInputNames();
        var rule = _schema.AddRule(name, version, outputs.Outputs, inputs);
        return new RuleBuilder<TInputs, TOutput>(rule, _shape);
    }

    private static string[] GetInputNames()
    {
        var type = typeof(TInputs);
        var layout = ObjectLayout.Of(type);
        var names = Array.ConvertAll(layout.Members, static input => input.Member.Name);
        // Otherwise nobody would notice that such a member has no source.
        var other = TypeMemberLayout.Collect(type)
            .Keys
            .Except(names, StringComparer.Ordinal)
            .FirstOrDefault();
        if (other is not null)
        {
            var message = $"Member '{other}' of '{type.FullName}' cannot be an input, because neither a constructor nor an initializer can set it.";
            throw new InvalidOperationException(message);
        }
        return names;
    }
}

/// <summary>A rule without classes for its inputs and outputs. Say which kinds it outputs, then create it.</summary>
[CodingRules.ConfigurationBuilder]
public sealed class RuleOutputsBuilder
{
    private readonly SchemaModel _schema;
    private readonly List<RuleOutput> _outputs = [];

    internal RuleOutputsBuilder(SchemaModel schema)
    {
        _schema = schema;
    }

    /// <summary>Each job makes exactly one fact of <paramref name="kind" />.</summary>
    public RuleOutputsBuilder Producing(FactKind kind) => Add(kind, FactsCardinality.One);

    /// <summary>Each job makes one fact of <paramref name="kind" /> or none.</summary>
    public RuleOutputsBuilder ProducingOptional(FactKind kind) => Add(kind, FactsCardinality.Optional);

    /// <summary>Each job makes any number of facts of <paramref name="kind" />, also none.</summary>
    public RuleOutputsBuilder ProducingMany(FactKind kind) => Add(kind, FactsCardinality.Many);

    /// <inheritdoc cref="RuleOutputsBuilder{TInputs, TOutput}.Create" />
    public RuleBuilder Create(string name, int version)
    {
        var rule = _schema.AddRule(name, version, [.. _outputs], requiredInputs: []);
        return new RuleBuilder(rule);
    }

    private RuleOutputsBuilder Add(FactKind kind, FactsCardinality cardinality)
    {
        var schema = _schema.RequireOwned(kind, nameof(kind));
        var output = new RuleOutput(schema, cardinality);
        _outputs.Add(output);
        return this;
    }
}

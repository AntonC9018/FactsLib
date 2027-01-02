using System.Linq.Expressions;
using FactsLib.Native;

namespace FactsLib;

/// <summary>A kind that the jobs of a rule output, and how many facts of it.</summary>
internal readonly record struct RuleOutput(KindSchema Kind, FactsCardinality Cardinality);

/// <summary>An input of a rule, whose source is declared.</summary>
internal sealed class InputSchema(RuleSchema rule, NativeInputId nativeId, string name, KindSchema kind)
{
    private Func<IReadOnlyList<PropertySchema>>? _findProperties;

    internal RuleSchema Rule { get; } = rule;
    internal NativeInputId NativeId { get; } = nativeId;
    internal string Name { get; } = name;
    internal KindSchema Kind { get; } = kind;

    /// <summary>How its facts are searched for, or null for the anchor.</summary>
    internal SearchSchema? Search { get; private init; }

    /// <summary>Whether a job reads a set of facts.</summary>
    internal bool IsSet => Search is SetLookupSchema;

    /// <param name="rule">The rule.</param>
    /// <param name="nativeId">The id of the input.</param>
    /// <param name="name">The saved name of the input.</param>
    /// <param name="kind">The kind of the fact.</param>
    /// <param name="mayBeNull">Whether a job runs without the fact, or null if that is unknown.</param>
    internal static InputSchema NewLookup(
        RuleSchema rule,
        NativeInputId nativeId,
        string name,
        KindSchema kind,
        bool? mayBeNull)
    {
        return new InputSchema(rule, nativeId, name, kind)
        {
            Search = new LookupSchema(rule, inputName: name, mayBeNull),
        };
    }

    /// <summary>Creates an input that is a set of facts.</summary>
    internal static InputSchema NewSetLookup(RuleSchema rule, NativeInputId nativeId, string name, KindSchema kind)
    {
        return new InputSchema(rule, nativeId, name, kind)
        {
            Search = new SetLookupSchema(rule, inputName: name),
        };
    }

    /// <summary>
    /// The properties whose changes make a job run again, once the engine is being opened. Null means the whole
    /// fact, and an empty list that only its existence counts.
    /// </summary>
    internal IReadOnlyList<PropertySchema>? InvalidatingProperties { get; private set; }

    /// <summary>Checks the schema of an input id, which is null if the id is not initialized.</summary>
    internal static InputSchema Require(InputId input)
    {
        if (input.Schema is null)
        {
            throw new ArgumentException(message: "The InputId is not initialized.", paramName: nameof(input));
        }
        return input.Schema;
    }

    /// <inheritdoc cref="Require(InputId)" />
    internal static InputSchema Require(InputSetId input)
    {
        if (input.Schema is null)
        {
            throw new ArgumentException(message: "The InputSetId is not initialized.", paramName: nameof(input));
        }
        return input.Schema;
    }

    internal TSearch RequireSearch<TSearch>() where TSearch : SearchSchema
    {
        if (Search is not TSearch search)
        {
            var message = $"Input '{Name}' is not declared with a {typeof(TSearch).Name}.";
            throw new EngineBugException(message);
        }
        return search;
    }

    /// <summary>Checks that a condition of this input can use the values of another.</summary>
    internal void RequireEarlier(InputSchema source)
    {
        if (!ReferenceEquals(objA: source.Rule, objB: Rule) || source.NativeId.Number >= NativeId.Number)
        {
            var message = $"Input '{source.Name}' must be declared before '{Name}', in the same rule.";
            throw new ArgumentException(message);
        }
    }

    /// <summary>Finds an input that was declared before this one, or returns null.</summary>
    internal InputSchema? FindEarlier(string name) =>
        Rule.Inputs.FirstOrDefault(input => input.Name == name && input.NativeId.Number < NativeId.Number);

    internal void InvalidateBy(LambdaExpression properties)
    {
        ArgumentNullException.ThrowIfNull(properties);
        InvalidateBy(() => PropertySelection.Find(this, properties));
    }

    internal void InvalidateBy(ReadOnlySpan<PropertyId> properties)
    {
        if (properties.IsEmpty)
        {
            throw new ArgumentException(message: "Name at least one property.", paramName: nameof(properties));
        }
        var found = new PropertySchema[properties.Length];
        for (var i = 0; i < found.Length; i++)
        {
            found[i] = PropertySchema.Require(properties[i].Property, Kind);
        }
        InvalidateBy(() => found);
    }

    internal void InvalidateOnlyByExistence() => InvalidateBy(static () => []);

    /// <param name="findProperties">
    /// Called when the engine opens, because a kind can get properties after the rule was declared.
    /// </param>
    private void InvalidateBy(Func<IReadOnlyList<PropertySchema>> findProperties)
    {
        Rule.OwnerSchema.ThrowIfFrozen();
        if (_findProperties is not null)
        {
            var message = $"What invalidates input '{Name}' of rule '{Rule.Name}' is already declared.";
            throw new InvalidOperationException(message);
        }
        _findProperties = findProperties;
    }

    internal void FindInvalidatingProperties() => InvalidatingProperties = _findProperties?.Invoke();
}

internal sealed class RuleSchema(
    SchemaModel ownerSchema,
    NativeRuleId nativeId,
    string name,
    ImplementationVersion version,
    IReadOnlyList<RuleOutput> outputs,
    IReadOnlyList<string> requiredInputs)
{
    private readonly List<InputSchema> _inputs = [];
    private IRule? _rule;

    /// <summary>The object that the host has, for errors and reports that name the rule.</summary>
    internal IRule Rule
    {
        get
        {
            if (_rule is null)
            {
                var message = $"Rule '{Name}' was not set.";
                throw new EngineBugException(message);
            }
            return _rule;
        }
        set => _rule = value;
    }

    internal SchemaModel OwnerSchema { get; } = ownerSchema;
    internal NativeRuleId NativeId { get; } = nativeId;
    internal string Name { get; } = name;
    internal ImplementationVersion Version { get; } = version;
    internal IReadOnlyList<RuleOutput> Outputs { get; } = outputs;
    internal IReadOnlyList<InputSchema> Inputs => _inputs;

    /// <summary>Adds the only input whose facts decide which jobs exist.</summary>
    internal InputSchema AddAnchor(string inputName, KindSchema kind)
    {
        OwnerSchema.ThrowIfFrozen();
        OwnerSchema.EnsureKindOwned(kind, nameof(kind));
        if (FindAnchor() is { } anchor)
        {
            var message = $"Rule '{Name}' already has the anchor '{anchor.Name}'.";
            throw new InvalidOperationException(message);
        }
        var input = new InputSchema(this, NextInputId, inputName, kind);
        AddInput(input);
        return input;
    }

    /// <summary>Adds an input whose fact each job searches for.</summary>
    /// <param name="inputName">The saved name of the input.</param>
    /// <param name="kind">The kind of the fact.</param>
    /// <param name="mayBeNull">Whether a job runs without the fact, or null if that is unknown.</param>
    internal InputSchema AddLookup(string inputName, KindSchema kind, bool? mayBeNull)
    {
        OwnerSchema.ThrowIfFrozen();
        OwnerSchema.EnsureKindOwned(kind, nameof(kind));
        var input = InputSchema.NewLookup(this, NextInputId, inputName, kind, mayBeNull);
        AddInput(input);
        return input;
    }

    /// <summary>Adds an input for which each job reads every fact that it finds.</summary>
    internal InputSchema AddSetLookup(string inputName, KindSchema kind)
    {
        OwnerSchema.ThrowIfFrozen();
        OwnerSchema.EnsureKindOwned(kind, nameof(kind));
        var input = InputSchema.NewSetLookup(this, NextInputId, inputName, kind);
        AddInput(input);
        return input;
    }

    private NativeInputId NextInputId => new(NativeId, Number: (uint) _inputs.Count);

    private void AddInput(InputSchema input)
    {
        if (_inputs.Exists(other => other.Name == input.Name))
        {
            var message = $"Input '{input.Name}' of rule '{Name}' is already declared.";
            throw new InvalidOperationException(message);
        }
        _inputs.Add(input);
    }

    /// <summary>Returns the input whose facts decide which jobs exist, or null if there is only one job.</summary>
    internal InputSchema? FindAnchor() => _inputs.Find(static input => input.Search is null);

    /// <summary>Returns the input whose facts decide which jobs exist.</summary>
    internal InputSchema RequireAnchor()
    {
        if (FindAnchor() is not { } anchor)
        {
            var message = $"Rule '{Name}' has no anchor.";
            throw new EngineBugException(message);
        }
        return anchor;
    }

    /// <summary>Returns the input whose key a filter of the jobs can use.</summary>
    /// <param name="parameter">The name of the host's argument, for the exception.</param>
    internal InputSchema RequireAnchorToFilter(string parameter)
    {
        if (FindAnchor() is not { } anchor)
        {
            var message = $"Rule '{Name}' has no anchor, so it has only one job and nothing to filter.";
            throw new ArgumentException(message: message, paramName: parameter);
        }
        return anchor;
    }

    internal InputSchema GetInput(NativeInputId input) => _inputs[checked((int) input.Number)];

    /// <summary>Finds an input by the name of its member. Rules have few inputs, so this compares them all.</summary>
    internal InputSchema RequireInput(string inputName)
    {
        foreach (var input in _inputs)
        {
            if (input.Name == inputName)
            {
                return input;
            }
        }
        var message = $"Rule '{Name}' has no input '{inputName}'.";
        throw new ArgumentException(message);
    }

    /// <summary>
    /// Refuses an input without a source, which the engine would not know about, and finds the properties that
    /// the inputs name.
    /// </summary>
    internal void Validate()
    {
        foreach (var required in requiredInputs)
        {
            if (!_inputs.Exists(input => input.Name == required))
            {
                var message = $"Input '{required}' of rule '{Name}' has no source. Declare it with Anchor, Lookup or LookupSet.";
                throw new InvalidOperationException(message);
            }
        }
        foreach (var input in _inputs)
        {
            input.FindInvalidatingProperties();
            input.Search?.Validate();
        }
    }
}

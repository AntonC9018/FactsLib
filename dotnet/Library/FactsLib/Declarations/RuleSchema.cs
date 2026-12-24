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

    /// <summary>
    /// The properties whose changes make a job run again, once the engine is being opened. Null means the whole
    /// fact, and an empty list that only its existence counts.
    /// </summary>
    internal IReadOnlyList<PropertySchema>? InvalidatingProperties { get; private set; }

    /// <param name="findProperties">
    /// Called when the engine opens, because a kind can get properties after the rule was declared.
    /// </param>
    internal void InvalidateBy(Func<IReadOnlyList<PropertySchema>> findProperties)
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
    int version,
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
    internal int Version { get; } = version;
    internal IReadOnlyList<RuleOutput> Outputs { get; } = outputs;
    internal IReadOnlyList<InputSchema> Inputs => _inputs;

    /// <summary>Adds the only input whose facts decide which jobs exist.</summary>
    internal InputSchema AddAnchor(string inputName, KindSchema kind)
    {
        OwnerSchema.ThrowIfFrozen();
        OwnerSchema.EnsureKindOwned(kind, nameof(kind));
        // There are no other inputs than anchors yet.
        if (_inputs.Count > 0)
        {
            var message = $"Rule '{Name}' already has the anchor '{_inputs[0].Name}'.";
            throw new InvalidOperationException(message);
        }
        var id = new NativeInputId(NativeId, Number: (uint) _inputs.Count);
        var input = new InputSchema(this, id, inputName, kind);
        _inputs.Add(input);
        return input;
    }

    /// <summary>Returns the input whose facts decide which jobs exist.</summary>
    internal InputSchema RequireAnchor()
    {
        if (_inputs.Count == 0)
        {
            var message = $"Rule '{Name}' has no anchor.";
            throw new EngineBugException(message);
        }
        return _inputs[0];
    }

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
                var message = $"Input '{required}' of rule '{Name}' has no source. Declare it as the anchor of the rule.";
                throw new InvalidOperationException(message);
            }
        }
        foreach (var input in _inputs)
        {
            input.FindInvalidatingProperties();
        }
    }
}

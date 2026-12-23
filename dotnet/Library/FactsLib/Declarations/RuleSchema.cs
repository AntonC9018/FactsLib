using FactsLib.Native;

namespace FactsLib;

/// <summary>A kind that the jobs of a rule output, and how many facts of it.</summary>
internal readonly record struct RuleOutput(KindSchema Kind, FactsCardinality Cardinality);

/// <summary>An input of a rule, whose source is declared.</summary>
internal sealed record InputSchema(RuleSchema Rule, NativeInputId NativeId, string Name, KindSchema Kind);

internal sealed class RuleSchema(
    SchemaModel ownerSchema,
    NativeRuleId nativeId,
    string name,
    int version,
    IReadOnlyList<RuleOutput> outputs,
    IReadOnlyList<string> requiredInputs)
{
    private readonly List<InputSchema> _inputs = [];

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

    /// <summary>Refuses an input without a source. The engine does not know about such an input.</summary>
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
    }
}

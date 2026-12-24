using FactsLib.Native;

namespace FactsLib;

/// <summary>Declares a rule in the engine.</summary>
internal static class NativeRuleWriter
{
    internal static void Add(nint schema, RuleSchema rule)
    {
        AddRule(schema, rule);
        foreach (var output in rule.Outputs)
        {
            var code = NativeMethods.RuleAddOutput(
                schema,
                rule: rule.NativeId,
                kind: output.Kind.NativeId,
                output.Cardinality,
                out var error);
            NativeCall.ThrowIfError(code, in error);
        }
        foreach (var input in rule.Inputs)
        {
            AddInput(schema, input);
            if (input.InvalidatingProperties is { } properties)
            {
                AddInvalidation(schema, input.NativeId, properties);
            }
            if (input.Lookup is { } lookup)
            {
                AddLookup(schema, input.NativeId, lookup);
            }
        }
    }

    private static unsafe void AddRule(nint schema, RuleSchema rule)
    {
        var nameBytes = NativeCall.ToUtf8Bytes(rule.Name);
        fixed (byte* namePtr = nameBytes)
        {
            var declaration = new NativeRuleDeclaration
            {
                Name = NativeText.FromBytes(namePtr, nameBytes.Length),
                ImplementationVersion = (uint) rule.Version,
            };
            var code = NativeMethods.SchemaAddRule(schema, in declaration, rule: out var id, out var error);
            NativeCall.ThrowIfError(code, in error);
            FactsBuilder.EnsureSameId(found: id, expected: rule.NativeId, what: "rule");
        }
    }

    private static unsafe void AddInput(nint schema, InputSchema input)
    {
        var nameBytes = NativeCall.ToUtf8Bytes(input.Name);
        fixed (byte* namePtr = nameBytes)
        {
            var declaration = new NativeInputDeclaration
            {
                Name = NativeText.FromBytes(namePtr, nameBytes.Length),
                Kind = input.Kind.NativeId,
                Role = input.Lookup is null ? FactsInputRole.Anchor : FactsInputRole.Lookup,
            };
            var code = NativeMethods.RuleAddInput(
                schema,
                rule: input.Rule.NativeId,
                in declaration,
                input: out var id,
                out var error);
            NativeCall.ThrowIfError(code, in error);
            FactsBuilder.EnsureSameId(found: id, expected: input.NativeId, what: "input");
        }
    }

    private static unsafe void AddInvalidation(
        nint schema,
        NativeInputId input,
        IReadOnlyList<PropertySchema> properties)
    {
        FactsErrorCode code;
        NativeError error;
        if (properties.Count == 0)
        {
            code = NativeMethods.InputInvalidatedOnlyByExistence(schema, input, out error);
            NativeCall.ThrowIfError(code, in error);
            return;
        }
        NativePropertyId[] ids = [.. properties.Select(static property => property.NativeId)];
        fixed (NativePropertyId* items = ids)
        {
            var list = new NativePropertyIds
            {
                Items = items,
                Count = (uint) ids.Length,
            };
            code = NativeMethods.InputInvalidatedWhenAnyOfTheseChange(schema, input, list, out error);
            NativeCall.ThrowIfError(code, in error);
        }
    }

    private static void AddLookup(nint schema, NativeInputId input, LookupSchema lookup)
    {
        foreach (var condition in lookup.Conditions)
        {
            AddCondition(schema, input, condition);
        }
        foreach (var pick in lookup.Picks)
        {
            var order = pick.Order == PickOrder.Min ? FactsPickOrder.Min : FactsPickOrder.Max;
            var code = NativeMethods.InputPick(schema, input, order, pick.Property.NativeId, out var error);
            NativeCall.ThrowIfError(code, in error);
        }
        if (lookup.IsRequired)
        {
            var code = NativeMethods.InputBlockedIf(schema, input, FactsBlockedIf.Missing, out var error);
            NativeCall.ThrowIfError(code, in error);
        }
    }

    private static void AddCondition(nint schema, NativeInputId input, LookupCondition condition)
    {
        switch (condition)
        {
            case ConstantCondition constant:
                constant.Value.WriteTo(PropertySink.ForLookup(schema, input, constant.Searched.NativeId));
                return;
            case SourceCondition source:
                var code = NativeMethods.InputWhereInput(
                    schema,
                    input: input,
                    property: source.Searched.NativeId,
                    sourceInput: source.Source.NativeId,
                    sourceProperty: source.SourceProperty.NativeId,
                    out var error);
                NativeCall.ThrowIfError(code, in error);
                return;
            default:
                var message = $"Unknown condition type: {condition.GetType().Name}.";
                throw new EngineBugException(message);
        }
    }
}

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
            if (input.Search is { } search)
            {
                AddSearch(schema, input.NativeId, search);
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
                ImplementationVersion = new NativeImplementationVersion((uint) rule.Version.Value),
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
                Role = GetRole(input.Search),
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

    private static FactsInputRole GetRole(SearchSchema? search)
    {
        return search switch
        {
            null => FactsInputRole.Anchor,
            SetLookupSchema => FactsInputRole.LookupSet,
            _ => FactsInputRole.Lookup,
        };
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

    private static void AddSearch(nint schema, NativeInputId input, SearchSchema search)
    {
        foreach (var condition in search.Conditions)
        {
            AddCondition(schema, input, condition);
        }
        var blockedByCode = NativeMethods.InputBlockedBy(schema, input, search.BlockedBy.Flags, out var error);
        NativeCall.ThrowIfError(blockedByCode, in error);
        switch (search)
        {
            case LookupSchema lookup:
                AddLookup(schema, input, lookup);
                return;
            case SetLookupSchema lookup:
                AddSetLookup(schema, input, lookup);
                return;
            default:
                var message = $"Unknown search type: {search.GetType().Name}.";
                throw new EngineBugException(message);
        }
    }

    private static void AddLookup(nint schema, NativeInputId input, LookupSchema lookup)
    {
        foreach (var pick in lookup.Picks)
        {
            var order = pick.Order == PickOrder.Min ? FactsPickOrder.Min : FactsPickOrder.Max;
            var code = NativeMethods.InputPick(schema, input, order, pick.Property.NativeId, out var error);
            NativeCall.ThrowIfError(code, in error);
        }
        if (lookup.IsRequired)
        {
            AddBlockedIf(schema, input, FactsBlockedIf.Missing);
        }
    }

    private static void AddSetLookup(nint schema, NativeInputId input, SetLookupSchema lookup)
    {
        foreach (var match in lookup.Matches)
        {
            AddMatch(schema, input, match);
        }
        if (lookup.IsBlockedIfEmpty)
        {
            AddBlockedIf(schema, input, FactsBlockedIf.Empty);
        }
    }

    private static void AddBlockedIf(nint schema, NativeInputId input, FactsBlockedIf condition)
    {
        var code = NativeMethods.InputBlockedIf(schema, input, condition, out var error);
        NativeCall.ThrowIfError(code, in error);
    }

    private static unsafe void AddMatch(nint schema, NativeInputId input, MatchSchema match)
    {
        NativeMatchCondition[] conditions =
        [
            .. match.Conditions.Select(static condition => new NativeMatchCondition(
                Property: condition.Searched.NativeId,
                condition.Comparison.ToNative(),
                SetProperty: condition.SourceProperty.NativeId)),
        ];
        NativeMatchNullCheck[] nullChecks =
        [
            .. match.NullChecks.Select(static check => new NativeMatchNullCheck(
                check.SourceProperty.NativeId,
                check.Comparison.ToNative())),
        ];
        fixed (NativeMatchCondition* conditionsPtr = conditions)
        {
            fixed (NativeMatchNullCheck* nullChecksPtr = nullChecks)
            {
                var declaration = new NativeMatch
                {
                    Set = match.Set.NativeId,
                    Conditions = conditionsPtr,
                    ConditionCount = (nuint) conditions.Length,
                    NullChecks = nullChecksPtr,
                    NullCheckCount = (nuint) nullChecks.Length,
                    Blocks = match.Blocks,
                };
                var code = NativeMethods.InputMatch(schema, input, in declaration, out var error);
                NativeCall.ThrowIfError(code, in error);
            }
        }
    }

    private static void AddCondition(nint schema, NativeInputId input, LookupCondition condition)
    {
        var comparison = condition.Comparison.ToNative();
        FactsErrorCode code;
        NativeError error;
        switch (condition)
        {
            case ConstantCondition constant:
                var equalTo = new NativeCondition(input, constant.Searched.NativeId, comparison);
                constant.Value.WriteTo(PropertySink.ForLookup(schema, equalTo));
                return;
            case NullCondition missing:
                var equalToNull = new NativeCondition(input, missing.Searched.NativeId, comparison);
                code = NativeMethods.InputWhereMissing(schema, in equalToNull, out error);
                break;
            case SourceCondition source:
                var equalToSource = new NativeCondition(input, source.Searched.NativeId, comparison);
                code = NativeMethods.InputWhereInput(
                    schema,
                    in equalToSource,
                    sourceInput: source.Source.NativeId,
                    sourceProperty: source.SourceProperty.NativeId,
                    out error);
                break;
            case SourceNullCondition check:
                code = NativeMethods.InputWhereEarlierMissing(
                    schema,
                    input: input,
                    sourceInput: check.Source.NativeId,
                    sourceProperty: check.SourceProperty.NativeId,
                    comparison,
                    out error);
                break;
            default:
                var message = $"Unknown condition type: {condition.GetType().Name}.";
                throw new EngineBugException(message);
        }
        NativeCall.ThrowIfError(code, in error);
    }
}

namespace FactsLib;

// The builders take tuples, so that a list of comparisons stays short.
#pragma warning disable CR0900

/// <summary>Reads the conditions of an input that are declared with property ids.</summary>
internal static class ByHandConditions
{
    internal static IReadOnlyList<LookupCondition> FromFilter(InputSchema input, Filter filter)
    {
        var conditions = new List<LookupCondition>();
        // A filter can be nested deeply, so recursion could overflow the stack.
        var left = new Stack<FilterNode>([filter.RequireFor(input.Kind)]);
        while (left.TryPop(out var node))
        {
            if (node is BinaryFilterNode { IsAnd: true } and)
            {
                left.Push(and.Right);
                left.Push(and.Left);
                continue;
            }
            var condition = node is NotFilterNode not
                ? ToCondition(not.Negated, Comparison.NotEqual)
                : ToCondition(node, Comparison.Equal);
            conditions.Add(condition);
        }
        return conditions;
    }

    /// <summary>Compares the fact to find with that of an input that was declared before.</summary>
    internal static IReadOnlyList<SourceCondition> FromComparisons(
        InputSchema input,
        InputSchema source,
        ReadOnlySpan<(PropertyId Searched, Comparison Comparison, PropertyId Earlier)> comparisons)
    {
        input.RequireEarlier(source);
        if (comparisons.IsEmpty)
        {
            const string message = "There must be at least one comparison.";
            throw new ArgumentException(message: message, paramName: nameof(comparisons));
        }
        var conditions = new List<SourceCondition>(comparisons.Length);
        foreach (var (searchedId, comparison, earlierId) in comparisons)
        {
            var searched = PropertySchema.Require(searchedId.Property, input.Kind);
            var earlier = PropertySchema.Require(earlierId.Property, source.Kind);
            if (LookupConditionReader.FindMismatch(searched: searched, source: earlier) is { } mismatch)
            {
                var message = $"The properties cannot be compared: {mismatch}.";
                throw new ArgumentException(message: message, paramName: nameof(comparisons));
            }
            var condition = new SourceCondition(
                Searched: searched,
                comparison.RequireDefined(),
                source,
                SourceProperty: earlier);
            conditions.Add(condition);
        }
        return conditions;
    }

    internal static ReadOnlySpan<(PropertyId Searched, Comparison Comparison, PropertyId Earlier)> ToComparisons(
        ReadOnlySpan<(PropertyId Searched, PropertyId Earlier)> equalities)
    {
        var comparisons = new (PropertyId, Comparison, PropertyId)[equalities.Length];
        for (var i = 0; i < equalities.Length; i++)
        {
            var (searched, earlier) = equalities[i];
            comparisons[i] = (searched, Comparison.Equal, earlier);
        }
        return comparisons;
    }

    private static LookupCondition ToCondition(FilterNode node, Comparison comparison)
    {
        switch (node)
        {
            case EqualsFilterNode equal:
                return new ConstantCondition(equal.Property, comparison, equal.Value);
            case MissingFilterNode missing:
                return new NullCondition(missing.Property, comparison);
            default:
                const string message = "A lookup can use only filters made with EqualTo or IsMissing and joined with "
                    + "`&`. `!` can be used only before one of those two.";
                throw new ArgumentException(message: message, paramName: "filter");
        }
    }
}

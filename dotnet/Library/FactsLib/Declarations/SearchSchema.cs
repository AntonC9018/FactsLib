namespace FactsLib;

/// <summary>How a job searches for one or all facts of an input.</summary>
/// <param name="rule">The rule.</param>
/// <param name="inputName">The saved name of the input.</param>
internal abstract class SearchSchema(RuleSchema rule, string inputName)
{
    private readonly List<LookupCondition> _conditions = [];

    internal IReadOnlyList<LookupCondition> Conditions => _conditions;

    /// <summary>The unfinished jobs for which a job waits before it searches.</summary>
    internal BlockingJobs BlockedBy { get; private set; }

    /// <summary>Names the input in errors.</summary>
    protected string Name => $"Rule '{rule.Name}', input '{inputName}'";

    internal void AddConditions(IEnumerable<LookupCondition> conditions)
    {
        ThrowIfFrozen();
        _conditions.AddRange(conditions);
    }

    internal void BlockBy(BlockingJobs jobs)
    {
        ThrowIfFrozen();
        BlockedBy |= jobs;
    }

    /// <summary>Checks what can only be known once everything is declared.</summary>
    internal virtual void Validate()
    {
    }

    protected void ThrowIfFrozen() => rule.OwnerSchema.ThrowIfFrozen();
}

/// <summary>What the search requires of a fact to find, or of an earlier one.</summary>
internal abstract record LookupCondition(Comparison Comparison);

/// <summary>Compares a property of the fact to find with a value.</summary>
internal sealed record ConstantCondition(
    PropertySchema Searched,
    Comparison Comparison,
    FactValue Value) : LookupCondition(Comparison);

/// <summary>Compares a property of the fact to find with null.</summary>
internal sealed record NullCondition(
    PropertySchema Searched,
    Comparison Comparison) : LookupCondition(Comparison);

/// <param name="Searched">The property of the fact to find.</param>
/// <param name="Comparison">How it is compared.</param>
/// <param name="Source">An earlier input.</param>
/// <param name="SourceProperty">The property of its fact that has the value.</param>
internal sealed record SourceCondition(
    PropertySchema Searched,
    Comparison Comparison,
    InputSchema Source,
    PropertySchema SourceProperty) : LookupCondition(Comparison);

/// <summary>Compares a property of an earlier fact with null. If this fails, that fact finds nothing.</summary>
internal sealed record SourceNullCondition(
    InputSchema Source,
    PropertySchema SourceProperty,
    Comparison Comparison) : LookupCondition(Comparison);

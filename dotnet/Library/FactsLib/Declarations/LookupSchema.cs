namespace FactsLib;

/// <summary>How a job searches for the fact of an input.</summary>
/// <param name="rule">The rule.</param>
/// <param name="inputName">The saved name of the input.</param>
/// <param name="mayBeNull">Whether the type of the input allows <c>null</c>, or null if that is unknown.</param>
internal sealed class LookupSchema(RuleSchema rule, string inputName, bool? mayBeNull)
{
    private readonly List<LookupCondition> _conditions = [];
    private readonly List<LookupPick> _picks = [];
    private bool _isDeclaredRequired;

    internal IReadOnlyList<LookupCondition> Conditions => _conditions;
    internal IReadOnlyList<LookupPick> Picks => _picks;

    /// <summary>Whether a job waits until there is such a fact.</summary>
    internal bool IsRequired => _isDeclaredRequired || mayBeNull == false;

    internal void AddConditions(IReadOnlyList<LookupCondition> conditions)
    {
        ThrowIfFrozen();
        _conditions.AddRange(conditions);
    }

    /// <summary>Adds the first pick.</summary>
    internal void AddPick(LookupPick pick)
    {
        ThrowIfFrozen();
        if (_picks.Count > 0)
        {
            var message = $"{Name} already has a pick. Use ThenBy, ThenMaxBy or ThenMinBy to decide between facts that tie.";
            throw new InvalidOperationException(message);
        }
        _picks.Add(pick);
    }

    /// <summary>Adds a pick between the facts that tie in those before it.</summary>
    internal void AddNextPick(LookupPick pick)
    {
        ThrowIfFrozen();
        if (_picks.Count == 0)
        {
            var message = $"{Name} has no pick yet. Call PickBy, PickMaxBy or PickMinBy first.";
            throw new InvalidOperationException(message);
        }
        _picks.Add(pick);
    }

    internal void Require()
    {
        ThrowIfFrozen();
        _isDeclaredRequired = true;
    }

    internal void Validate()
    {
        if (mayBeNull is null && !_isDeclaredRequired)
        {
            const string fix = "Call BlockedIfMissing(), or enable nullable reference types for the class of the inputs.";
            var message = $"{Name}: its type does not say whether it may be null. {fix}";
            throw new InvalidOperationException(message);
        }
    }

    private string Name => $"Rule '{rule.Name}', input '{inputName}'";

    private void ThrowIfFrozen() => rule.OwnerSchema.ThrowIfFrozen();
}

/// <summary>A property of the fact to find that must have a certain value.</summary>
internal abstract record LookupCondition(PropertySchema Searched);

internal sealed record ConstantCondition(PropertySchema Searched, FactValue Value) : LookupCondition(Searched);

/// <param name="Searched">The property of the fact to find.</param>
/// <param name="Source">An earlier input.</param>
/// <param name="SourceProperty">The property of its fact that has the value.</param>
internal sealed record SourceCondition(
    PropertySchema Searched,
    InputSchema Source,
    PropertySchema SourceProperty) : LookupCondition(Searched);

internal readonly record struct LookupPick(PropertySchema Property, PickOrder Order)
{
    internal static LookupPick Create(PropertySchema property, PickOrder order)
    {
        // These are saved as signed integers, so the greatest ones would count as the least.
        if (property.ClrType.IsEnum && Enum.GetUnderlyingType(property.ClrType) == typeof(ulong))
        {
            var message = $"A pick cannot use '{property.Name}', because its enum is based on ulong.";
            throw new ArgumentException(message: message, paramName: nameof(property));
        }
        return new LookupPick(property, order.RequireDefined());
    }
}

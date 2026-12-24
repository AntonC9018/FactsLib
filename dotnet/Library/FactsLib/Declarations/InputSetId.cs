namespace FactsLib;

/// <summary>An input of a rule that is a set of facts.</summary>
public readonly record struct InputSetId
{
    internal readonly InputSchema? Schema;

    internal InputSetId(InputSchema? schema)
    {
        Schema = schema;
    }

    /// <summary>The saved name of the input.</summary>
    public string Name => Schema?.Name ?? string.Empty;
}

/// <summary>
/// An input of a rule with the inputs <typeparamref name="TInputs" />, which reads a set of
/// <typeparamref name="TFact" />.
/// </summary>
public readonly record struct InputSetId<TInputs, TFact> where TInputs : notnull where TFact : notnull
{
    internal readonly InputSchema? Schema;

    internal InputSetId(InputSchema? schema)
    {
        Schema = schema;
    }

    /// <summary>The saved name of the input.</summary>
    public string Name => Schema?.Name ?? string.Empty;

    /// <summary>Converts to an untyped <see cref="InputSetId" />.</summary>
    public static implicit operator InputSetId(InputSetId<TInputs, TFact> input) => new(input.Schema);
}

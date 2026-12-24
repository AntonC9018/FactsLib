namespace FactsLib;

/// <summary>An input of a rule.</summary>
public readonly record struct InputId
{
    internal readonly InputSchema? Schema;

    internal InputId(InputSchema? schema)
    {
        Schema = schema;
    }

    /// <summary>The saved name of the input.</summary>
    public string Name => Schema?.Name ?? string.Empty;
}

/// <summary>An input of a rule with the inputs <typeparamref name="TInputs" />, which reads a <typeparamref name="TFact" />.</summary>
public readonly record struct InputId<TInputs, TFact> where TInputs : notnull where TFact : notnull
{
    internal readonly InputSchema? Schema;

    internal InputId(InputSchema? schema)
    {
        Schema = schema;
    }

    /// <summary>The saved name of the input.</summary>
    public string Name => Schema?.Name ?? string.Empty;

    /// <summary>Converts to an untyped <see cref="InputId" />.</summary>
    public static implicit operator InputId(InputId<TInputs, TFact> input) => new(input.Schema);
}

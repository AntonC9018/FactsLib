namespace FactsLib;

/// <summary>A property id of a fact kind bound to a CLR type, for code that does not know the types.</summary>
internal interface IFactPropertyId
{
    PropertySchema? Property { get; }
}

/// <summary>An untyped property identifier.</summary>
public readonly record struct PropertyId
{
    internal readonly PropertySchema? Property;

    internal PropertyId(PropertySchema? property)
    {
        Property = property;
    }

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;
}

/// <summary>A required property identifier with value type <typeparamref name="T" />.</summary>
public readonly record struct PropertyId<T> where T : notnull
{
    internal readonly PropertySchema? Property;

    internal PropertyId(PropertySchema? property)
    {
        Property = property;
    }

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;

    /// <summary>Converts to an untyped <see cref="PropertyId" />.</summary>
    public static implicit operator PropertyId(PropertyId<T> property) =>
        new(property.Property);

    internal PropertySchema RequireFor(KindSchema kind) => PropertySchema.Require(Property, kind);
}

/// <summary>An optional property identifier with value type <typeparamref name="T" />.</summary>
public readonly record struct OptionalPropertyId<T> where T : notnull
{
    internal readonly PropertySchema? Property;

    internal OptionalPropertyId(PropertySchema? property)
    {
        Property = property;
    }

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;

    /// <summary>Builds a filter matching facts where this property is missing.</summary>
    public Filter IsMissing() => Filter.Missing(Property);

    /// <summary>Converts to an untyped <see cref="PropertyId" />.</summary>
    public static implicit operator PropertyId(OptionalPropertyId<T> property) =>
        new(property.Property);

    internal PropertySchema RequireFor(KindSchema kind) => PropertySchema.Require(Property, kind);
}

/// <summary>A required property identifier on <typeparamref name="TFact" /> with value type <typeparamref name="T" />.</summary>
public readonly record struct PropertyId<TFact, T> : IFactPropertyId where TFact : notnull where T : notnull
{
    internal readonly PropertySchema? Property;

    internal PropertyId(PropertySchema? property)
    {
        Property = property;
    }

    PropertySchema? IFactPropertyId.Property => Property;

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;

    /// <summary>Converts to <see cref="PropertyId{T}" />.</summary>
    public static implicit operator PropertyId<T>(PropertyId<TFact, T> property) =>
        new(property.Property);

    /// <summary>Converts to an untyped <see cref="PropertyId" />.</summary>
    public static implicit operator PropertyId(PropertyId<TFact, T> property) =>
        new(property.Property);

    internal PropertySchema RequireFor(KindSchema kind) => PropertySchema.Require(Property, kind);
}

/// <summary>An optional property identifier on <typeparamref name="TFact" /> with value type <typeparamref name="T" />.</summary>
public readonly record struct OptionalPropertyId<TFact, T> : IFactPropertyId where TFact : notnull where T : notnull
{
    internal readonly PropertySchema? Property;

    internal OptionalPropertyId(PropertySchema? property)
    {
        Property = property;
    }

    PropertySchema? IFactPropertyId.Property => Property;

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;

    /// <summary>Builds a filter matching facts where this property is missing.</summary>
    public Filter<TFact> IsMissing() => new(Filter.Missing(Property));

    /// <summary>Converts to <see cref="OptionalPropertyId{T}" />.</summary>
    public static implicit operator OptionalPropertyId<T>(OptionalPropertyId<TFact, T> property) =>
        new(property.Property);

    /// <summary>Converts to an untyped <see cref="PropertyId" />.</summary>
    public static implicit operator PropertyId(OptionalPropertyId<TFact, T> property) =>
        new(property.Property);

    internal PropertySchema RequireFor(KindSchema kind) => PropertySchema.Require(Property, kind);
}

using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// Declares the properties of a fact kind without a class. It converts to the <see cref="FactKind" />, which makes
/// facts and keys.
/// </summary>
public sealed class FactKindBuilder
{
    private readonly KindSchema _schema;

    internal FactKindBuilder(KindSchema schema)
    {
        _schema = schema;
    }

    /// <summary>Adds a required or key property to this kind.</summary>
    public PropertyId<T> AddProperty<T>(string name, PropertyFlags flags = PropertyFlags.None) where T : notnull
    {
        var property = _schema.Declare<T>(name, flags.ToNative());
        return new PropertyId<T>(property);
    }

    /// <summary>Adds an optional property to this kind.</summary>
    public OptionalPropertyId<T> AddOptionalProperty<T>(string name) where T : notnull
    {
        var property = _schema.Declare<T>(name, FactsPropertyFlags.Optional);
        return new OptionalPropertyId<T>(property);
    }

    /// <summary>Returns the declared kind.</summary>
    public static implicit operator FactKind(FactKindBuilder builder)
    {
        ArgumentNullException.ThrowIfNull(builder);
        return new(builder._schema);
    }
}

/// <summary>
/// Declares properties of the fact kind of <typeparamref name="TFact" />. It converts to the
/// <see cref="FactKind{TFact}" />, which makes facts and keys.
/// </summary>
public sealed class FactKindBuilder<TFact> where TFact : notnull
{
    private readonly KindSchema _schema;

    internal FactKindBuilder(KindSchema schema)
    {
        _schema = schema;
    }

    /// <summary>Adds a required or key property to this kind.</summary>
    public PropertyId<TFact, T> AddProperty<T>(string name, PropertyFlags flags = PropertyFlags.None)
        where T : notnull
    {
        var property = _schema.Declare<T>(name, flags.ToNative());
        return new PropertyId<TFact, T>(property);
    }

    /// <summary>Adds an optional property to this kind.</summary>
    public OptionalPropertyId<TFact, T> AddOptionalProperty<T>(string name) where T : notnull
    {
        var property = _schema.Declare<T>(name, FactsPropertyFlags.Optional);
        return new OptionalPropertyId<TFact, T>(property);
    }

    /// <summary>Returns the declared kind.</summary>
    public static implicit operator FactKind<TFact>(FactKindBuilder<TFact> builder)
    {
        ArgumentNullException.ThrowIfNull(builder);
        return new(builder._schema);
    }

    /// <summary>Returns the declared kind, for code that does not know its class.</summary>
    public static implicit operator FactKind(FactKindBuilder<TFact> builder)
    {
        ArgumentNullException.ThrowIfNull(builder);
        return new(builder._schema);
    }
}

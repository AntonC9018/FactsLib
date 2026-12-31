using System.Linq.Expressions;

namespace FactsLib;

/// <summary>A declared fact kind without a class.</summary>
public readonly record struct FactKind
{
    internal readonly KindSchema? Schema;

    internal FactKind(KindSchema schema)
    {
        Schema = schema;
    }

    /// <summary>The name of the fact kind.</summary>
    public string Name => Schema?.Name ?? string.Empty;

    /// <summary>Starts building a new untyped fact of this kind.</summary>
    public Fact NewFact() => new(RequireSchema());

    /// <summary>Starts building a key for this kind.</summary>
    public FactKeyBuilder NewKey() => new(RequireSchema());

    internal KindSchema RequireSchema()
    {
        if (Schema is null)
        {
            throw new InvalidOperationException("FactKind is not initialized.");
        }
        return Schema;
    }
}

/// <summary>A declared fact kind whose facts are <typeparamref name="TFact" />.</summary>
public readonly record struct FactKind<TFact> where TFact : notnull
{
    internal readonly KindSchema? Schema;

    internal FactKind(KindSchema schema)
    {
        Schema = schema;
    }

    /// <summary>The name of the fact kind.</summary>
    public string Name => Schema?.Name ?? string.Empty;

    /// <summary>Starts building a fact initialized from <paramref name="value" />.</summary>
    public Fact<TFact> NewFact(TFact value)
    {
        ArgumentNullException.ThrowIfNull(value);
        var schema = RequireSchema();
        var buffer = new FactRowBuffer(schema);
        schema.WriteObject(value, buffer);
        return new Fact<TFact>(buffer);
    }

    /// <summary>Starts building a key for this kind.</summary>
    public FactKeyBuilder<TFact> NewKey() => new(RequireSchema());

    /// <summary>Reads a filter of these facts once, so that queries do not have to read it again.</summary>
    /// <inheritdoc cref="Filter.Parse{TFact}(Expression{Func{TFact, bool}})" />
    public Filter<TFact, ValueTuple> CreateFilter(Expression<Func<TFact, bool>> filter)
    {
        var shape = FilterParser<ValueTuple>.Parse(filter);
        return shape.NewFilter<TFact>(default);
    }

    /// <summary>Reads a filter of these facts once, which each query then gives the values that it compares with.</summary>
    /// <inheritdoc cref="Filter.Parse{TFact}(Expression{Func{TFact, bool}})" />
    public ParsedFilter<TFact, T> CreateFilter<T>(Expression<Func<TFact, T, bool>> filter)
    {
        var shape = FilterParser<T>.Parse(filter);
        return new ParsedFilter<TFact, T>(shape);
    }

    /// <summary>Reads a filter of these facts once, which each query then gives the values that it compares with.</summary>
    /// <inheritdoc cref="Filter.Parse{TFact}(Expression{Func{TFact, bool}})" />
    public ParsedFilter<TFact, T1, T2> CreateFilter<T1, T2>(Expression<Func<TFact, T1, T2, bool>> filter)
    {
        var shape = FilterParser<ValueTuple<T1, T2>>.Parse(filter);
        return new ParsedFilter<TFact, T1, T2>(shape);
    }

    /// <summary>Reads a filter of these facts once, which each query then gives the values that it compares with.</summary>
    /// <inheritdoc cref="Filter.Parse{TFact}(Expression{Func{TFact, bool}})" />
    public ParsedFilter<TFact, T1, T2, T3> CreateFilter<T1, T2, T3>(Expression<Func<TFact, T1, T2, T3, bool>> filter)
    {
        var shape = FilterParser<ValueTuple<T1, T2, T3>>.Parse(filter);
        return new ParsedFilter<TFact, T1, T2, T3>(shape);
    }

    /// <summary>Converts to an untyped <see cref="FactKind" />.</summary>
    public static implicit operator FactKind(FactKind<TFact> kind)
    {
        if (kind.Schema is null)
        {
            return default;
        }
        return new FactKind(kind.Schema);
    }

    internal KindSchema RequireSchema()
    {
        if (Schema is null)
        {
            throw new InvalidOperationException("FactKind is not initialized.");
        }
        return Schema;
    }
}

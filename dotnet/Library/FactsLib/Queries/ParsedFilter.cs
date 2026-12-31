using System.Linq.Expressions;
using FactsLib.Generated;

namespace FactsLib;

public readonly partial struct Filter
{
    /// <summary>Reads a filter once, so that queries do not have to read it again.</summary>
    /// <param name="filter">
    /// Returns whether a fact matches. The engine must be able to check all of it. A variable from outside of it is
    /// read again by each query.
    /// </param>
    /// <exception cref="ArgumentException">The engine cannot check a part of it.</exception>
    public static Filter<TFact, ValueTuple> Parse<TFact>(Expression<Func<TFact, bool>> filter) where TFact : notnull
    {
        var shape = FilterParser<ValueTuple>.Parse(filter);
        return shape.NewFilter<TFact>(default);
    }

    /// <summary>Reads a filter once, which each query then gives the value that it compares with.</summary>
    /// <param name="filter">Takes the fact and the value. Write their types, which finds the type arguments.</param>
    /// <inheritdoc cref="Parse{TFact}(Expression{Func{TFact, bool}})" />
    public static ParsedFilter<TFact, T> Parse<TFact, T>(Expression<Func<TFact, T, bool>> filter)
        where TFact : notnull
    {
        var shape = FilterParser<T>.Parse(filter);
        return new ParsedFilter<TFact, T>(shape);
    }

    /// <summary>Reads a filter once, which each query then gives the values that it compares with.</summary>
    /// <param name="filter">Takes the fact and the values. Write their types, which finds the type arguments.</param>
    /// <inheritdoc cref="Parse{TFact}(Expression{Func{TFact, bool}})" />
    public static ParsedFilter<TFact, T1, T2> Parse<TFact, T1, T2>(Expression<Func<TFact, T1, T2, bool>> filter)
        where TFact : notnull
    {
        var shape = FilterParser<ValueTuple<T1, T2>>.Parse(filter);
        return new ParsedFilter<TFact, T1, T2>(shape);
    }

    /// <inheritdoc cref="Parse{TFact, T1, T2}(Expression{Func{TFact, T1, T2, bool}})" />
    public static ParsedFilter<TFact, T1, T2, T3> Parse<TFact, T1, T2, T3>(
        Expression<Func<TFact, T1, T2, T3, bool>> filter) where TFact : notnull
    {
        var shape = FilterParser<ValueTuple<T1, T2, T3>>.Parse(filter);
        return new ParsedFilter<TFact, T1, T2, T3>(shape);
    }
}

/// <summary>A filter without the value that it compares with. Keep it in a static field.</summary>
public sealed class ParsedFilter<TFact, T> where TFact : notnull
{
    private readonly FilterShape<T> _shape;

    internal ParsedFilter(FilterShape<T> shape)
    {
        _shape = shape;
    }

    /// <summary>Returns the filter that compares with a value.</summary>
    public Filter<TFact, T> With(T value) => _shape.NewFilter<TFact>(value);
}

/// <summary>A filter without the values that it compares with. Keep it in a static field.</summary>
public sealed class ParsedFilter<TFact, T1, T2> where TFact : notnull
{
    private readonly FilterShape<ValueTuple<T1, T2>> _shape;

    internal ParsedFilter(FilterShape<ValueTuple<T1, T2>> shape)
    {
        _shape = shape;
    }

    /// <summary>Returns the filter that compares with some values.</summary>
    public Filter<TFact, ValueTuple<T1, T2>> With(T1 first, T2 second) =>
        _shape.NewFilter<TFact>(new ValueTuple<T1, T2>(first, second));
}

/// <inheritdoc cref="ParsedFilter{TFact, T1, T2}" />
public sealed class ParsedFilter<TFact, T1, T2, T3> where TFact : notnull
{
    private readonly FilterShape<ValueTuple<T1, T2, T3>> _shape;

    internal ParsedFilter(FilterShape<ValueTuple<T1, T2, T3>> shape)
    {
        _shape = shape;
    }

    /// <inheritdoc cref="ParsedFilter{TFact, T1, T2}.With" />
    public Filter<TFact, ValueTuple<T1, T2, T3>> With(T1 first, T2 second, T3 third) =>
        _shape.NewFilter<TFact>(new ValueTuple<T1, T2, T3>(first, second, third));
}

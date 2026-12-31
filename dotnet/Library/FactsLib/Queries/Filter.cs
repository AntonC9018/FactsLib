namespace FactsLib;

/// <summary>A filter built from property ids of an untyped fact kind.</summary>
public readonly partial struct Filter
{
    internal readonly FilterNode? Node;
    internal readonly KindSchema? Owner;

    internal Filter(KindSchema owner, FilterNode node)
    {
        Owner = owner;
        Node = node;
    }

    internal static Filter Missing(PropertySchema? property)
    {
        var required = PropertySchema.Require(property);
        return new Filter(required.Kind, new MissingFilterNode(required));
    }

    internal static Filter EqualTo(PropertySchema? property, FactValue value)
    {
        var required = PropertySchema.Require(property);
        return new Filter(required.Kind, new EqualsFilterNode(required, value));
    }

    internal static Filter EqualToValue<T>(PropertySchema? property, T value)
    {
        ArgumentNullException.ThrowIfNull(value);
        var copy = PropertyCodec.ToFactValue(value);
        return EqualTo(property, copy);
    }

    /// <summary>Fails if the filter cannot be used on facts of <paramref name="kind" />.</summary>
    internal FilterNode RequireFor(KindSchema kind)
    {
        if (Owner is null || Node is null)
        {
            throw new ArgumentException(message: "Filter is not initialized.", paramName: "filter");
        }
        if (!ReferenceEquals(objA: Owner, objB: kind))
        {
            throw new ArgumentException(message: "Filter belongs to a different fact kind.", paramName: "filter");
        }
        return Node;
    }

    /// <summary>Combines two filters with logical AND.</summary>
    public static Filter operator &(Filter left, Filter right) =>
        Combine(left: left, right: right, isAnd: true);

    /// <summary>Combines two filters with logical OR.</summary>
    public static Filter operator |(Filter left, Filter right) =>
        Combine(left: left, right: right, isAnd: false);

    /// <summary>
    /// Matches the facts that a filter does not match. <c>!name.EqualTo("Ion")</c> also matches those without a name.
    /// </summary>
    public static Filter operator !(Filter filter)
    {
        if (filter.Owner is null || filter.Node is null)
        {
            throw new ArgumentException("Filter is not initialized.");
        }
        return new Filter(filter.Owner, new NotFilterNode(filter.Node));
    }

    private static Filter Combine(Filter left, Filter right, bool isAnd)
    {
        if (left.Owner is null || left.Node is null)
        {
            throw new ArgumentException("Filter is not initialized.");
        }
        if (right.Owner is null || right.Node is null)
        {
            throw new ArgumentException("Filter is not initialized.");
        }
        if (!ReferenceEquals(objA: left.Owner, objB: right.Owner))
        {
            throw new ArgumentException("Cannot combine filters for different fact kinds.");
        }
        var combined = new BinaryFilterNode(left: left.Node, right: right.Node, isAnd: isAnd);
        return new Filter(left.Owner, combined);
    }
}

/// <summary>A filter built from property ids of a fact kind bound to <typeparamref name="TFact" />.</summary>
public readonly struct Filter<TFact> where TFact : notnull
{
    private readonly Filter _filter;

    internal Filter(Filter filter)
    {
        _filter = filter;
    }

    internal FilterNode RequireFor(KindSchema kind) => _filter.RequireFor(kind);

    /// <summary>Combines two filters with logical AND.</summary>
    public static Filter<TFact> operator &(Filter<TFact> left, Filter<TFact> right) =>
        new(left._filter & right._filter);

    /// <summary>Combines two filters with logical OR.</summary>
    public static Filter<TFact> operator |(Filter<TFact> left, Filter<TFact> right) =>
        new(left._filter | right._filter);

    /// <inheritdoc cref="Filter.op_LogicalNot" />
    public static Filter<TFact> operator !(Filter<TFact> filter) => new(!filter._filter);
}

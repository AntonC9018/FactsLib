namespace FactsLib;

/// <summary>A filter built from property ids of an untyped fact kind.</summary>
public readonly struct Filter
{
    private readonly KindSchema? _owner;
    private readonly CompiledFilter _compiled;

    internal Filter(KindSchema owner, CompiledFilter compiled)
    {
        _owner = owner;
        _compiled = compiled;
    }

    private Filter(KindSchema owner, FilterNode node)
        : this(owner, new CompiledFilter(node))
    {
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
    internal CompiledFilter RequireFor(KindSchema kind)
    {
        var owner = RequireOwner();
        if (!ReferenceEquals(objA: owner, objB: kind))
        {
            throw new ArgumentException(message: "Filter belongs to a different fact kind.", paramName: "filter");
        }
        return _compiled;
    }

    /// <summary>Fails if the filter cannot be used on the jobs of <paramref name="rule" />.</summary>
    internal CompiledFilter RequireFor(RuleSchema rule)
    {
        var anchor = rule.RequireAnchorToFilter(parameter: "filter");
        var compiled = RequireFor(anchor.Kind);
        if (!compiled.UsesOnlyKey)
        {
            var message = $"A filter of the jobs of '{rule.Name}' can only use the key of '{anchor.Name}'.";
            throw new ArgumentException(message: message, paramName: "filter");
        }
        return compiled;
    }

    /// <summary>Combines two filters with logical AND.</summary>
    public static Filter operator &(Filter left, Filter right)
    {
        var owner = RequireSameOwner(left: left, right: right);
        return new Filter(owner, left._compiled.And(right._compiled));
    }

    /// <summary>Combines two filters with logical OR.</summary>
    /// <exception cref="ArgumentException">One of them has a part that the engine cannot check.</exception>
    public static Filter operator |(Filter left, Filter right)
    {
        var owner = RequireSameOwner(left: left, right: right);
        var combined = new BinaryFilterNode(
            left: left._compiled.RequireOnlyEngine(),
            right: right._compiled.RequireOnlyEngine(),
            isAnd: false);
        return new Filter(owner, combined);
    }

    /// <summary>
    /// Matches the facts that a filter does not match. <c>!name.EqualTo("Ion")</c> also matches those without a name.
    /// </summary>
    /// <exception cref="ArgumentException">The filter has a part that the engine cannot check.</exception>
    public static Filter operator !(Filter filter)
    {
        var owner = filter.RequireOwner();
        var negated = filter._compiled.RequireOnlyEngine();
        return new Filter(owner, new NotFilterNode(negated));
    }

    private static KindSchema RequireSameOwner(Filter left, Filter right)
    {
        var owner = left.RequireOwner();
        if (!ReferenceEquals(objA: owner, objB: right.RequireOwner()))
        {
            throw new ArgumentException("Cannot combine filters for different fact kinds.");
        }
        return owner;
    }

    private KindSchema RequireOwner()
    {
        return _owner ?? throw new ArgumentException("Filter is not initialized.");
    }
}

/// <summary>
/// A filter of the facts of a kind with a class, or of the jobs of a rule with classes. See
/// <see cref="FilterExtensions" />.
/// </summary>
/// <typeparam name="TFact">The class of the facts, or the one of the inputs of the rule.</typeparam>
public readonly struct Filter<TFact> where TFact : notnull
{
    private readonly Filter _filter;

    internal Filter(Filter filter)
    {
        _filter = filter;
    }

    internal CompiledFilter RequireFor(KindSchema kind) => _filter.RequireFor(kind);

    internal CompiledFilter RequireFor(RuleSchema rule) => _filter.RequireFor(rule);

    /// <summary>Combines two filters with logical AND.</summary>
    public static Filter<TFact> operator &(Filter<TFact> left, Filter<TFact> right) =>
        new(left._filter & right._filter);

    /// <summary>Combines two filters with logical OR.</summary>
    public static Filter<TFact> operator |(Filter<TFact> left, Filter<TFact> right) =>
        new(left._filter | right._filter);

    /// <inheritdoc cref="Filter.op_LogicalNot" />
    public static Filter<TFact> operator !(Filter<TFact> filter) => new(!filter._filter);
}

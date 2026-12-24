using System.Linq.Expressions;

namespace FactsLib;

/// <summary>
/// Declares an input that each job searches for. It converts to the <see cref="InputId{TInputs, TFact}" />, which
/// reads the input in a job. If several facts match, the job fails, unless a pick decides between them.
/// </summary>
[CodingRules.ConfigurationBuilder]
public sealed class LookupBuilder<TInputs, TFact> where TInputs : notnull where TFact : notnull
{
    private readonly InputSchema _schema;
    private readonly LookupSchema _lookup;

    internal LookupBuilder(InputSchema input)
    {
        _schema = input;
        _lookup = input.RequireLookup();
    }

    /// <summary>
    /// Finds only the facts that meet this condition, and those of earlier calls. Without any, every fact matches.
    /// </summary>
    /// <param name="condition">
    /// Compares properties of the fact with constants, variables, or properties of the inputs declared before, such
    /// as <c>(i, s) => s.Student == i.Student.Id</c>. It can use only <c>==</c>, <c>&amp;&amp;</c> and
    /// <see cref="Facts" />. It is read once, now. A missing value matches nothing.
    /// </param>
    public LookupBuilder<TInputs, TFact> Where(Expression<Func<TInputs, TFact, bool>> condition)
    {
        ArgumentNullException.ThrowIfNull(condition);
        _lookup.AddConditions(LookupConditionReader.Read(_schema, condition));
        return this;
    }

    /// <summary>If several facts match, finds the one with the least or greatest value of a property.</summary>
    /// <param name="property">
    /// An integer or timestamp property, such as <c>s => s.SubmittedAt</c>. A missing value loses to any other.
    /// </param>
    /// <param name="order">Which value wins.</param>
    public LookupBuilder<TInputs, TFact> PickBy<TValue>(Expression<Func<TFact, TValue>> property, PickOrder order)
    {
        _lookup.AddPick(NewPick(property, order));
        return this;
    }

    /// <summary>If several facts match, finds the one with the greatest value of a property.</summary>
    /// <inheritdoc cref="PickBy" path="/param[@name='property']" />
    public LookupBuilder<TInputs, TFact> PickMaxBy<TValue>(Expression<Func<TFact, TValue>> property) =>
        PickBy(property, PickOrder.Max);

    /// <summary>If several facts match, finds the one with the least value of a property.</summary>
    /// <inheritdoc cref="PickBy" path="/param[@name='property']" />
    public LookupBuilder<TInputs, TFact> PickMinBy<TValue>(Expression<Func<TFact, TValue>> property) =>
        PickBy(property, PickOrder.Min);

    /// <summary>Decides between the facts that tie in all picks before.</summary>
    /// <inheritdoc cref="PickBy" path="/param" />
    public LookupBuilder<TInputs, TFact> ThenBy<TValue>(Expression<Func<TFact, TValue>> property, PickOrder order)
    {
        _lookup.AddNextPick(NewPick(property, order));
        return this;
    }

    /// <summary>Finds the one with the greatest value among the facts that tie in all picks before.</summary>
    /// <inheritdoc cref="PickBy" path="/param[@name='property']" />
    public LookupBuilder<TInputs, TFact> ThenMaxBy<TValue>(Expression<Func<TFact, TValue>> property) =>
        ThenBy(property, PickOrder.Max);

    /// <summary>Finds the one with the least value among the facts that tie in all picks before.</summary>
    /// <inheritdoc cref="PickBy" path="/param[@name='property']" />
    public LookupBuilder<TInputs, TFact> ThenMinBy<TValue>(Expression<Func<TFact, TValue>> property) =>
        ThenBy(property, PickOrder.Min);

    /// <summary>
    /// Makes a job wait until there is such a fact, even if the type of the input allows <c>null</c>.
    /// </summary>
    public LookupBuilder<TInputs, TFact> BlockedIfMissing()
    {
        _lookup.Require();
        return this;
    }

    /// <inheritdoc cref="AnchorBuilder{TInputs, TFact}.InvalidatedWhenAnyOfTheseChange" />
    public LookupBuilder<TInputs, TFact> InvalidatedWhenAnyOfTheseChange<TProperties>(
        Expression<Func<TFact, TProperties>> properties)
    {
        _schema.InvalidateBy(properties);
        return this;
    }

    /// <inheritdoc cref="AnchorBuilder{TInputs, TFact}.InvalidatedOnlyByExistence" />
    public LookupBuilder<TInputs, TFact> InvalidatedOnlyByExistence()
    {
        _schema.InvalidateOnlyByExistence();
        return this;
    }

    private LookupPick NewPick<TValue>(Expression<Func<TFact, TValue>> property, PickOrder order)
    {
        ArgumentNullException.ThrowIfNull(property);
        return new LookupPick(PropertySelection.FindSingle(_schema, property), order.RequireDefined());
    }

    /// <summary>Returns the id that reads the input in a job.</summary>
    public static implicit operator InputId<TInputs, TFact>(LookupBuilder<TInputs, TFact> lookup)
    {
        ArgumentNullException.ThrowIfNull(lookup);
        return new(lookup._schema);
    }

    /// <summary>Returns the id that reads the input in a job, for code that does not know the types.</summary>
    public static implicit operator InputId(LookupBuilder<TInputs, TFact> lookup)
    {
        ArgumentNullException.ThrowIfNull(lookup);
        return new(lookup._schema);
    }
}

/// <summary>
/// Declares an input that each job of a rule without classes searches for. It converts to the <see cref="InputId" />,
/// which reads the input in a job. If several facts match, the job fails, unless a pick decides between them.
/// </summary>
[CodingRules.ConfigurationBuilder]
public sealed class LookupBuilder
{
    private readonly InputSchema _schema;
    private readonly LookupSchema _lookup;

    internal LookupBuilder(InputSchema input)
    {
        _schema = input;
        _lookup = input.RequireLookup();
    }

    /// <summary>
    /// Finds only the facts with the same value as an input that was declared before. A missing value matches
    /// nothing. The facts must also meet the conditions of all other calls.
    /// </summary>
    /// <param name="searchedProperty">A property of the fact to find.</param>
    /// <param name="sourceInput">The input that has the value.</param>
    /// <param name="sourceProperty">The property of that input. It must have the type of the other.</param>
    public LookupBuilder Where(PropertyId searchedProperty, InputId sourceInput, PropertyId sourceProperty)
    {
        var searched = PropertySchema.Require(searchedProperty.Property, _schema.Kind);
        var source = InputSchema.Require(sourceInput);
        if (!_schema.CanUse(source))
        {
            var message = $"Input '{source.Name}' must be declared before '{_schema.Name}', in the same rule.";
            throw new ArgumentException(message: message, paramName: nameof(sourceInput));
        }
        var found = PropertySchema.Require(sourceProperty.Property, source.Kind);
        if (LookupConditionReader.FindMismatch(searched: searched, source: found) is { } mismatch)
        {
            var message = $"The properties cannot be compared: {mismatch}.";
            throw new ArgumentException(message: message, paramName: nameof(sourceProperty));
        }
        _lookup.AddConditions([new SourceCondition(Searched: searched, source, SourceProperty: found)]);
        return this;
    }

    /// <summary>
    /// Finds only the facts that match a filter, such as <c>type.EqualTo(DocType.Title)</c>. It can use only
    /// <c>EqualTo</c> and <c>&amp;</c>. The facts must also meet the conditions of all other calls.
    /// </summary>
    public LookupBuilder Where(Filter filter)
    {
        var conditions = new List<LookupCondition>();
        AddConditions(filter.RequireFor(_schema.Kind), conditions);
        _lookup.AddConditions(conditions);
        return this;
    }

    private static void AddConditions(FilterNode node, List<LookupCondition> conditions)
    {
        switch (node)
        {
            case EqualsFilterNode equal:
                var condition = new ConstantCondition(equal.Property, equal.Value);
                conditions.Add(condition);
                return;
            case BinaryFilterNode { IsAnd: true } and:
                AddConditions(node: and.Left, conditions);
                AddConditions(node: and.Right, conditions);
                return;
            default:
                const string message = "A lookup can use only filters made with EqualTo and joined with `&`.";
                throw new ArgumentException(message: message, paramName: "filter");
        }
    }

    /// <inheritdoc cref="LookupBuilder{TInputs, TFact}.PickBy" />
    public LookupBuilder PickBy(PropertyId property, PickOrder order)
    {
        _lookup.AddPick(NewPick(property, order));
        return this;
    }

    /// <inheritdoc cref="LookupBuilder{TInputs, TFact}.PickMaxBy" />
    public LookupBuilder PickMaxBy(PropertyId property) => PickBy(property, PickOrder.Max);

    /// <inheritdoc cref="LookupBuilder{TInputs, TFact}.PickMinBy" />
    public LookupBuilder PickMinBy(PropertyId property) => PickBy(property, PickOrder.Min);

    /// <inheritdoc cref="LookupBuilder{TInputs, TFact}.ThenBy" />
    public LookupBuilder ThenBy(PropertyId property, PickOrder order)
    {
        _lookup.AddNextPick(NewPick(property, order));
        return this;
    }

    /// <inheritdoc cref="LookupBuilder{TInputs, TFact}.ThenMaxBy" />
    public LookupBuilder ThenMaxBy(PropertyId property) => ThenBy(property, PickOrder.Max);

    /// <inheritdoc cref="LookupBuilder{TInputs, TFact}.ThenMinBy" />
    public LookupBuilder ThenMinBy(PropertyId property) => ThenBy(property, PickOrder.Min);

    /// <summary>Makes a job wait until there is such a fact, even if the input was declared as optional.</summary>
    public LookupBuilder BlockedIfMissing()
    {
        _lookup.Require();
        return this;
    }

    /// <inheritdoc cref="AnchorBuilder.InvalidatedWhenAnyOfTheseChange" />
    public LookupBuilder InvalidatedWhenAnyOfTheseChange(params ReadOnlySpan<PropertyId> properties)
    {
        _schema.InvalidateBy(properties);
        return this;
    }

    /// <inheritdoc cref="AnchorBuilder{TInputs, TFact}.InvalidatedOnlyByExistence" />
    public LookupBuilder InvalidatedOnlyByExistence()
    {
        _schema.InvalidateOnlyByExistence();
        return this;
    }

    private LookupPick NewPick(PropertyId property, PickOrder order) =>
        new(PropertySchema.Require(property.Property, _schema.Kind), order.RequireDefined());

    /// <summary>Returns the id that reads the input in a job.</summary>
    public static implicit operator InputId(LookupBuilder lookup)
    {
        ArgumentNullException.ThrowIfNull(lookup);
        return new(lookup._schema);
    }
}

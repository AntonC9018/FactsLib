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
        _lookup = input.RequireSearch<LookupSchema>();
    }

    /// <summary>
    /// Finds only the facts that meet this condition, and those of earlier calls. Without any, every fact matches.
    /// </summary>
    /// <param name="condition">
    /// Compares properties of the fact with constants, variables, or properties of the inputs declared before, such
    /// as <c>(inputs, student) => student.Id == inputs.Thesis.Student</c>. It can also compare a property of such an
    /// input with <c>null</c>. It can use only <c>==</c>, <c>!=</c>, <c>&amp;&amp;</c> and <see cref="Facts" />.
    /// It is read once, now. Null equals null, and differs from any value.
    /// </param>
    public LookupBuilder<TInputs, TFact> Where(Expression<Func<TInputs, TFact, bool>> condition)
    {
        ArgumentNullException.ThrowIfNull(condition);
        _lookup.AddConditions(LookupConditionReader.ReadWhere(_schema, condition));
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

    /// <summary>
    /// Makes a job also wait for these unfinished jobs before it searches, whatever
    /// <see cref="ExecuteAllOptions.BlockedBy" /> says. Calling it again adds to them.
    /// </summary>
    public LookupBuilder<TInputs, TFact> BlockedBy(BlockingJobs jobs)
    {
        _lookup.BlockBy(jobs);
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
        return LookupPick.Create(PropertySelection.FindSingle(_schema, property), order);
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
        _lookup = input.RequireSearch<LookupSchema>();
    }

    // Without classes, a comparison is written as a tuple, so that a list of them stays short.
#pragma warning disable CR0900
    /// <summary>
    /// Finds only the facts with the same values as an input that was declared before. Null equals null, and differs
    /// from any value. The facts must also meet the conditions of all other calls.
    /// </summary>
    /// <param name="input">The input that has the values.</param>
    /// <param name="equalities">
    /// The properties of the fact to find, each with the property of the input that it must equal. The two must have
    /// the same type.
    /// </param>
    public LookupBuilder Where(
        InputId input,
        ReadOnlySpan<(PropertyId Searched, PropertyId Earlier)> equalities)
    {
        return Where(input, ByHandConditions.ToComparisons(equalities));
    }

    /// <summary>
    /// Finds only the facts whose values compare like this with those of an input that was declared before. Null
    /// equals null, and differs from any value. The facts must also meet the conditions of all other calls.
    /// </summary>
    /// <param name="input">The input that has the values.</param>
    /// <param name="comparisons">
    /// The properties of the fact to find, each with the property of the input that it is compared with. The two must
    /// have the same type.
    /// </param>
    public LookupBuilder Where(
        InputId input,
        ReadOnlySpan<(PropertyId Searched, Comparison Comparison, PropertyId Earlier)> comparisons)
    {
        var source = InputSchema.Require(input);
        _lookup.AddConditions(ByHandConditions.FromComparisons(input: _schema, source: source, comparisons));
        return this;
    }
#pragma warning restore CR0900

    /// <summary>
    /// Finds only the facts that match a filter, such as <c>type.EqualTo(DocType.Title)</c>. It can use only
    /// <c>EqualTo</c>, <c>IsMissing</c>, <c>&amp;</c>, and <c>!</c> before one of the first two. The facts must also
    /// meet the conditions of all other calls.
    /// </summary>
    public LookupBuilder Where(Filter filter)
    {
        _lookup.AddConditions(ByHandConditions.FromFilter(_schema, filter));
        return this;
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

    /// <inheritdoc cref="LookupBuilder{TInputs, TFact}.BlockedBy" />
    public LookupBuilder BlockedBy(BlockingJobs jobs)
    {
        _lookup.BlockBy(jobs);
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
        LookupPick.Create(PropertySchema.Require(property.Property, _schema.Kind), order);

    /// <summary>Returns the id that reads the input in a job.</summary>
    public static implicit operator InputId(LookupBuilder lookup)
    {
        ArgumentNullException.ThrowIfNull(lookup);
        return new(lookup._schema);
    }
}

using System.Linq.Expressions;

namespace FactsLib;

/// <summary>
/// Declares an input that is the set of all facts that each job finds. It converts to the
/// <see cref="InputSetId{TInputs, TFact}" />, which reads the set in a job.
/// </summary>
[CodingRules.ConfigurationBuilder]
public sealed class SetLookupBuilder<TInputs, TFact> where TInputs : notnull where TFact : notnull
{
    private readonly InputSchema _schema;
    private readonly SetLookupSchema _lookup;

    internal SetLookupBuilder(InputSchema input)
    {
        _schema = input;
        _lookup = input.RequireSearch<SetLookupSchema>();
    }

    /// <summary>Finds only the facts that meet this condition, and those of all other calls.</summary>
    /// <inheritdoc cref="LookupBuilder{TInputs, TFact}.Where" path="/param" />
    public SetLookupBuilder<TInputs, TFact> Where(Expression<Func<TInputs, TFact, bool>> condition)
    {
        ArgumentNullException.ThrowIfNull(condition);
        _lookup.AddConditions(LookupConditionReader.ReadWhere(_schema, condition));
        return this;
    }

    /// <summary>
    /// Finds only the facts that belong to a fact in an earlier set, such as the classification of each page. Each
    /// call is independent, even on the same set.
    /// </summary>
    /// <param name="set">The earlier set, such as <c>inputs => inputs.Pages</c>.</param>
    /// <param name="condition">
    /// Compares a fact of that set with the fact to find, such as
    /// <c>(page, classification) => classification.Page == page.Key</c>. It can also compare a property of either
    /// with <c>null</c>. It can use only <c>==</c>, <c>!=</c>, <c>&amp;&amp;</c> and <see cref="Facts" />.
    /// It is read once, now. Null equals null, and differs from any value.
    /// </param>
    /// <param name="match">Says when this match makes a job wait. Without it, never.</param>
    public SetLookupBuilder<TInputs, TFact> Match<TSource>(
        Expression<Func<TInputs, FactCollection<TSource>>> set,
        Expression<Func<TSource, TFact, bool>> condition,
        Action<MatchBuilder>? match = null) where TSource : notnull
    {
        ArgumentNullException.ThrowIfNull(condition);
        var member = InputMember.Find<TInputs>(set);
        var source = FindSet(member.Name);
        var conditions = LookupConditionReader.ReadMatch(input: _schema, set: source, condition);
        var blocks = MatchBuilder.Read(match);
        // A check of the fact to find alone is the same in a match as outside.
        _lookup.AddConditions(conditions.OfType<NullCondition>());
        var schema = new MatchSchema(
            source,
            [.. conditions.OfType<SourceCondition>()],
            [.. conditions.OfType<SourceNullCondition>()],
            blocks);
        _lookup.AddMatch(schema);
        return this;
    }

    /// <summary>Makes a job wait while the set is empty.</summary>
    public SetLookupBuilder<TInputs, TFact> BlockedIfEmpty()
    {
        _lookup.BlockIfEmpty();
        return this;
    }

    /// <inheritdoc cref="LookupBuilder{TInputs, TFact}.BlockedBy" />
    public SetLookupBuilder<TInputs, TFact> BlockedBy(BlockingJobs jobs)
    {
        _lookup.BlockBy(jobs);
        return this;
    }

    /// <summary>
    /// Runs a job again only if one of these properties changes in a fact of the set, or if a fact joins or leaves
    /// the set. Without this, any change of such a fact does.
    /// </summary>
    /// <inheritdoc cref="AnchorBuilder{TInputs, TFact}.InvalidatedWhenAnyOfTheseChange" path="/param" />
    public SetLookupBuilder<TInputs, TFact> InvalidatedWhenAnyOfTheseChange<TProperties>(
        Expression<Func<TFact, TProperties>> properties)
    {
        _schema.InvalidateBy(properties);
        return this;
    }

    /// <summary>Runs a job again only if a fact joins or leaves the set, and not if one of its facts changes.</summary>
    public SetLookupBuilder<TInputs, TFact> InvalidatedOnlyByExistence()
    {
        _schema.InvalidateOnlyByExistence();
        return this;
    }

    private InputSchema FindSet(string name)
    {
        if (_schema.FindEarlier(name) is not { IsSet: true } set)
        {
            var message = $"Input '{name}' must be declared with LookupSet before '{_schema.Name}'.";
            throw new ArgumentException(message: message, paramName: nameof(set));
        }
        return set;
    }

    /// <summary>Returns the id that reads the set in a job.</summary>
    public static implicit operator InputSetId<TInputs, TFact>(SetLookupBuilder<TInputs, TFact> lookup)
    {
        ArgumentNullException.ThrowIfNull(lookup);
        return new(lookup._schema);
    }

    /// <summary>Returns the id that reads the set in a job, for code that does not know the types.</summary>
    public static implicit operator InputSetId(SetLookupBuilder<TInputs, TFact> lookup)
    {
        ArgumentNullException.ThrowIfNull(lookup);
        return new(lookup._schema);
    }
}

/// <summary>
/// Declares an input of a rule without classes that is the set of all facts that each job finds. It converts to the
/// <see cref="InputSetId" />, which reads the set in a job.
/// </summary>
[CodingRules.ConfigurationBuilder]
public sealed class SetLookupBuilder
{
    private readonly InputSchema _schema;
    private readonly SetLookupSchema _lookup;

    internal SetLookupBuilder(InputSchema input)
    {
        _schema = input;
        _lookup = input.RequireSearch<SetLookupSchema>();
    }

    /// <inheritdoc cref="LookupBuilder.Where(Filter)" />
    public SetLookupBuilder Where(Filter filter)
    {
        _lookup.AddConditions(ByHandConditions.FromFilter(_schema, filter));
        return this;
    }

    // Without classes, a comparison is written as a tuple, so that a list of them stays short.
#pragma warning disable CR0900
    /// <inheritdoc cref="LookupBuilder.Where(InputId, ReadOnlySpan{ValueTuple{PropertyId, PropertyId}})" />
    public SetLookupBuilder Where(
        InputId input,
        ReadOnlySpan<(PropertyId Searched, PropertyId Earlier)> equalities)
    {
        return Where(input, ByHandConditions.ToComparisons(equalities));
    }

    /// <inheritdoc cref="LookupBuilder.Where(InputId, ReadOnlySpan{ValueTuple{PropertyId, Comparison, PropertyId}})" />
    public SetLookupBuilder Where(
        InputId input,
        ReadOnlySpan<(PropertyId Searched, Comparison Comparison, PropertyId Earlier)> comparisons)
    {
        var source = InputSchema.Require(input);
        _lookup.AddConditions(ByHandConditions.FromComparisons(input: _schema, source: source, comparisons));
        return this;
    }

    /// <summary>
    /// Finds only the facts with the same values as a fact in an earlier set. Null equals null, and differs from any
    /// value. Each call is independent, even on the same set.
    /// </summary>
    /// <param name="set">The earlier set.</param>
    /// <param name="equalities">
    /// The properties of the fact to find, each with the property of the earlier fact that it must equal. The two must
    /// have the same type.
    /// </param>
    /// <param name="match">Says when this match makes a job wait. Without it, never.</param>
    public SetLookupBuilder Match(
        InputSetId set,
        ReadOnlySpan<(PropertyId Searched, PropertyId Earlier)> equalities,
        Action<MatchBuilder>? match = null)
    {
        return Match(set, ByHandConditions.ToComparisons(equalities), match);
    }

    /// <summary>
    /// Finds only the facts whose values compare like this with those of a fact in an earlier set. Null equals null,
    /// and differs from any value. Each call is independent, even on the same set.
    /// </summary>
    /// <param name="set">The earlier set.</param>
    /// <param name="comparisons">
    /// The properties of the fact to find, each with the property of the earlier fact that it is compared with. The
    /// two must have the same type.
    /// </param>
    /// <param name="match">Says when this match makes a job wait. Without it, never.</param>
    public SetLookupBuilder Match(
        InputSetId set,
        ReadOnlySpan<(PropertyId Searched, Comparison Comparison, PropertyId Earlier)> comparisons,
        Action<MatchBuilder>? match = null)
    {
        var source = InputSchema.Require(set);
        var conditions = ByHandConditions.FromComparisons(input: _schema, source: source, comparisons);
        var blocks = MatchBuilder.Read(match);
        _lookup.AddMatch(new MatchSchema(source, conditions, NullChecks: [], blocks));
        return this;
    }
#pragma warning restore CR0900

    /// <summary>Makes a job wait while the set is empty.</summary>
    public SetLookupBuilder BlockedIfEmpty()
    {
        _lookup.BlockIfEmpty();
        return this;
    }

    /// <inheritdoc cref="LookupBuilder{TInputs, TFact}.BlockedBy" />
    public SetLookupBuilder BlockedBy(BlockingJobs jobs)
    {
        _lookup.BlockBy(jobs);
        return this;
    }

    /// <summary>
    /// Runs a job again only if one of these properties changes in a fact of the set, or if a fact joins or leaves
    /// the set. Without this, any change of such a fact does.
    /// </summary>
    public SetLookupBuilder InvalidatedWhenAnyOfTheseChange(params ReadOnlySpan<PropertyId> properties)
    {
        _schema.InvalidateBy(properties);
        return this;
    }

    /// <inheritdoc cref="SetLookupBuilder{TInputs, TFact}.InvalidatedOnlyByExistence" />
    public SetLookupBuilder InvalidatedOnlyByExistence()
    {
        _schema.InvalidateOnlyByExistence();
        return this;
    }

    /// <summary>Returns the id that reads the set in a job.</summary>
    public static implicit operator InputSetId(SetLookupBuilder lookup)
    {
        ArgumentNullException.ThrowIfNull(lookup);
        return new(lookup._schema);
    }
}

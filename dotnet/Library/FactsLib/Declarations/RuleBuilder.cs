using System.Linq.Expressions;
using System.Reflection;
using FactsLib.Generated;

namespace FactsLib;

/// <summary>
/// Declares where the inputs of a rule come from. It converts to the <see cref="Rule{TInputs, TOutput}" />, which
/// the host keeps to run its jobs.
/// </summary>
[CodingRules.ConfigurationBuilder]
public sealed class RuleBuilder<TInputs, TOutput> where TInputs : notnull
{
    private readonly Rule<TInputs, TOutput> _rule;

    internal RuleBuilder(RuleSchema schema, OutputsShape<TOutput> shape)
    {
        _rule = new Rule<TInputs, TOutput>(schema, shape);
    }

    /// <summary>Gives the rule one job for each current fact of a kind, which the job reads as this input.</summary>
    public AnchorBuilder<TInputs, TFact> Anchor<TFact>(Expression<Func<TInputs, TFact>> input) where TFact : notnull
    {
        var member = InputMember.Find<TInputs>(input);
        var kind = _rule.Schema.OwnerSchema.RequireKindByType(typeof(TFact));
        var anchor = _rule.Schema.AddAnchor(member.Name, kind);
        return new AnchorBuilder<TInputs, TFact>(anchor);
    }

    // The two differ in how the type says that the input may be null.
#pragma warning disable CR1001
    /// <summary>
    /// Makes each job search for the fact of this input. If there is none, a job runs without it if the type of the
    /// input allows <c>null</c>, and waits otherwise.
    /// </summary>
    public LookupBuilder<TInputs, TFact> Lookup<TFact>(Expression<Func<TInputs, TFact?>> input) where TFact : notnull
    {
        var member = InputMember.Find<TInputs>(input);
        bool? mayBeNull = typeof(TFact).IsValueType ? false : InputsShape<TInputs>.MayBeNull(member);
        return AddLookup<TFact>(member, mayBeNull);
    }

    /// <inheritdoc cref="Lookup{TFact}(Expression{Func{TInputs, TFact}})" />
    public LookupBuilder<TInputs, TFact> Lookup<TFact>(Expression<Func<TInputs, TFact?>> input) where TFact : struct =>
        AddLookup<TFact>(InputMember.Find<TInputs>(input), mayBeNull: true);
#pragma warning restore CR1001

    /// <summary>Makes each job search for all facts that match, in no guaranteed order. It may find none.</summary>
    public SetLookupBuilder<TInputs, TFact> LookupSet<TFact>(
        Expression<Func<TInputs, FactCollection<TFact>>> input) where TFact : notnull
    {
        var member = InputMember.Find<TInputs>(input);
        var kind = _rule.Schema.OwnerSchema.RequireKindByType(typeof(TFact));
        var lookup = _rule.Schema.AddSetLookup(member.Name, kind);
        return new SetLookupBuilder<TInputs, TFact>(lookup);
    }

    private LookupBuilder<TInputs, TFact> AddLookup<TFact>(MemberInfo member, bool? mayBeNull) where TFact : notnull
    {
        var kind = _rule.Schema.OwnerSchema.RequireKindByType(typeof(TFact));
        var lookup = _rule.Schema.AddLookup(member.Name, kind, mayBeNull);
        return new LookupBuilder<TInputs, TFact>(lookup);
    }

    /// <summary>Returns the declared rule, which is the same object each time.</summary>
    public static implicit operator Rule<TInputs, TOutput>(RuleBuilder<TInputs, TOutput> builder)
    {
        ArgumentNullException.ThrowIfNull(builder);
        return builder._rule;
    }
}

/// <summary>
/// Declares where the inputs of a rule without classes come from. It converts to the <see cref="Rule" />, which the
/// host keeps to run its jobs.
/// </summary>
[CodingRules.ConfigurationBuilder]
public sealed class RuleBuilder
{
    private readonly Rule _rule;

    internal RuleBuilder(RuleSchema schema)
    {
        _rule = new Rule(schema);
    }

    /// <summary>Gives the rule one job for each current fact of <paramref name="kind" />, which the job reads.</summary>
    /// <param name="input">The saved name of the input.</param>
    /// <param name="kind">The kind of the facts.</param>
    public AnchorBuilder Anchor(string input, FactKind kind)
    {
        ArgumentException.ThrowIfNullOrEmpty(input);
        var anchor = _rule.Schema.AddAnchor(input, kind.RequireSchema());
        return new AnchorBuilder(anchor);
    }

    /// <summary>
    /// Makes each job search for one fact of <paramref name="kind" />, and wait until there is one.
    /// </summary>
    /// <param name="input">The saved name of the input.</param>
    /// <param name="kind">The kind of the fact.</param>
    public LookupBuilder Lookup(string input, FactKind kind) => AddLookup(input, kind, mayBeNull: false);

    /// <summary>
    /// Makes each job search for one fact of <paramref name="kind" />, and run without it if there is none.
    /// </summary>
    /// <param name="input">The saved name of the input.</param>
    /// <param name="kind">The kind of the fact.</param>
    public LookupBuilder LookupOptional(string input, FactKind kind) => AddLookup(input, kind, mayBeNull: true);

    private LookupBuilder AddLookup(string input, FactKind kind, bool mayBeNull)
    {
        ArgumentException.ThrowIfNullOrEmpty(input);
        var lookup = _rule.Schema.AddLookup(input, kind.RequireSchema(), mayBeNull);
        return new LookupBuilder(lookup);
    }

    /// <summary>
    /// Makes each job search for all facts of <paramref name="kind" /> that match, in no guaranteed order. It may find
    /// none.
    /// </summary>
    /// <param name="input">The saved name of the input.</param>
    /// <param name="kind">The kind of the facts.</param>
    public SetLookupBuilder LookupSet(string input, FactKind kind)
    {
        ArgumentException.ThrowIfNullOrEmpty(input);
        var lookup = _rule.Schema.AddSetLookup(input, kind.RequireSchema());
        return new SetLookupBuilder(lookup);
    }

    /// <summary>Returns the declared rule, which is the same object each time.</summary>
    public static implicit operator Rule(RuleBuilder builder)
    {
        ArgumentNullException.ThrowIfNull(builder);
        return builder._rule;
    }
}

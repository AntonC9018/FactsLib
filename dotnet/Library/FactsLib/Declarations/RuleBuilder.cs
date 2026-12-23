using System.Linq.Expressions;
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
        ArgumentNullException.ThrowIfNull(input);
        if (input.Body is not MemberExpression { Expression: ParameterExpression } member)
        {
            var message = $"'{input}' must name a member of {typeof(TInputs).Name}, such as `i => i.Page`.";
            throw new ArgumentException(message: message, paramName: nameof(input));
        }
        var kind = _rule.Schema.OwnerSchema.RequireKindByType(typeof(TFact));
        var anchor = _rule.Schema.AddAnchor(member.Member.Name, kind);
        return new AnchorBuilder<TInputs, TFact>(anchor);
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

    /// <summary>Returns the declared rule, which is the same object each time.</summary>
    public static implicit operator Rule(RuleBuilder builder)
    {
        ArgumentNullException.ThrowIfNull(builder);
        return builder._rule;
    }
}

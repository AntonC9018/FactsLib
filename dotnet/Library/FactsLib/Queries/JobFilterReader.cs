using System.Linq.Expressions;

namespace FactsLib;

/// <summary>Turns a condition on the inputs of a rule into a filter of its anchor facts.</summary>
internal static class JobFilterReader
{
    internal static Filter Read(RuleSchema rule, LambdaExpression condition)
    {
        if (rule.FindAnchor() is not { } anchor)
        {
            var noAnchor = $"Rule '{rule.Name}' has no anchor, so it has only one job and nothing to filter.";
            throw new ArgumentException(message: noAnchor, paramName: nameof(condition));
        }
        var inputs = condition.Parameters[0];
        var replacer = new AnchorReplacer(inputs, anchor);
        var body = replacer.Visit(condition.Body);
        if (LambdaFilterCompiler.ContainsParameter(body, inputs))
        {
            throw NotOnlyKey();
        }

        var compiled = LambdaFilterCompiler.Compile(anchor.Kind, body, replacer.Fact);
        if (!compiled.UsesOnlyKey)
        {
            throw NotOnlyKey();
        }
        return new Filter(anchor.Kind, compiled);

        ArgumentException NotOnlyKey()
        {
            var message = $"A filter of the jobs of '{rule.Name}' can only use the key of '{anchor.Name}'.";
            return new ArgumentException(message: message, paramName: nameof(condition));
        }
    }

    /// <summary>Replaces the input that is the anchor with a parameter for only its fact.</summary>
    private sealed class AnchorReplacer(ParameterExpression inputs, InputSchema anchor) : ExpressionVisitor
    {
        internal ParameterExpression Fact { get; } = Expression.Parameter(anchor.Kind.ClrType!, name: anchor.Name);

        protected override Expression VisitMember(MemberExpression node)
        {
            if (node.Expression == inputs && node.Member.Name == anchor.Name)
            {
                return Fact;
            }
            return base.VisitMember(node);
        }
    }
}

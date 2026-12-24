using System.Linq.Expressions;
using System.Reflection;

namespace FactsLib;

/// <summary>Reads a lambda that names an input, such as <c>inputs => inputs.Page</c>.</summary>
internal static class InputMember
{
    internal static MemberInfo Find<TInputs>(LambdaExpression input)
    {
        ArgumentNullException.ThrowIfNull(input);
        if (input.Body is not MemberExpression { Expression: ParameterExpression } member)
        {
            var message = $"'{input}' must name a member of {typeof(TInputs).Name}, such as `inputs => inputs.Page`.";
            throw new ArgumentException(message: message, paramName: nameof(input));
        }
        return member.Member;
    }
}

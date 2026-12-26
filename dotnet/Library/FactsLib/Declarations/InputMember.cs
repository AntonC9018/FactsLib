using System.Linq.Expressions;
using System.Reflection;
using System.Runtime.CompilerServices;

namespace FactsLib;

/// <summary>Reads a lambda that names an input, such as <c>inputs => inputs.Page</c>.</summary>
internal static class InputMember
{
    /// <param name="input">The lambda.</param>
    /// <param name="paramName">What the caller calls the lambda, for the exception.</param>
    internal static MemberInfo Find<TInputs>(
        LambdaExpression input,
        [CallerArgumentExpression(nameof(input))] string? paramName = null)
    {
        ArgumentNullException.ThrowIfNull(input, paramName);
        if (input.Body is not MemberExpression { Expression: ParameterExpression } member)
        {
            var message = $"'{input}' must name a member of {typeof(TInputs).Name}, such as `inputs => inputs.Page`.";
            throw new ArgumentException(message: message, paramName: paramName);
        }
        return member.Member;
    }
}

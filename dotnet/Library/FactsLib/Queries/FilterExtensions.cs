using System.Linq.Expressions;

namespace FactsLib;

/// <summary>Extension methods that make filters for queries from conditions in C#.</summary>
/// <remarks>
/// Making a filter reads the condition and the variables in it, so a filter that is used several times should be
/// made only once.
/// </remarks>
public static class FilterExtensions
{
    /// <summary>Makes a filter of the facts of a kind, such as <c>p => p.Key.Pdf == "ion.pdf"</c>.</summary>
    public static Filter<TFact> Filter<TFact>(
        this FactKind<TFact> kind,
        Expression<Func<TFact, bool>> condition) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(condition);
        var schema = kind.RequireSchema();
        var compiled = LambdaFilterCompiler.Compile(schema, condition);
        return new Filter<TFact>(new Filter(schema, compiled));
    }

    /// <summary>
    /// Makes a filter of the jobs of a rule by the key of their anchor fact, such as
    /// <c>c => c.Page.Key.Pdf == "ion.pdf"</c>.
    /// </summary>
    /// <exception cref="ArgumentException">The condition uses something else, or the rule has no anchor.</exception>
    public static Filter<TInputs> Filter<TInputs, TOutput>(
        this Rule<TInputs, TOutput> rule,
        Expression<Func<TInputs, bool>> condition) where TInputs : notnull
    {
        ArgumentNullException.ThrowIfNull(rule);
        ArgumentNullException.ThrowIfNull(condition);
        return new Filter<TInputs>(JobFilterReader.Read(rule.Schema, condition));
    }
}

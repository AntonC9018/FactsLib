using System.Linq.Expressions;

namespace FactsLib;

/// <summary>Finds the properties that a lambda such as <c>c => new { c.Type, c.Name }</c> names.</summary>
internal static class PropertySelection
{
    internal static IReadOnlyList<PropertySchema> Find(InputSchema input, LambdaExpression selection)
    {
        var found = new List<PropertySchema>();
        foreach (var part in GetParts(selection.Body))
        {
            var countBefore = found.Count;
            AddProperties(input.Kind, part, selection.Parameters[0], found);
            if (found.Count == countBefore)
            {
                throw NewError(input, selection, $"'{part}' is not a property of '{input.Kind.Name}'");
            }
        }
        if (found.Count == 0)
        {
            throw NewError(input, selection, "no property is named");
        }
        return found;
    }

    /// <summary>Returns the members of an anonymous object, or the expression itself.</summary>
    private static IReadOnlyList<Expression> GetParts(Expression body)
    {
        if (body is NewExpression created && (created.Members is not null || created.Arguments.Count == 0))
        {
            return created.Arguments;
        }
        return [body];
    }

    private static void AddProperties(
        KindSchema kind,
        Expression part,
        ParameterExpression fact,
        List<PropertySchema> found)
    {
        if (LambdaFilterCompiler.TryResolveProperty(part, fact, kind, out var property))
        {
            found.Add(property);
            return;
        }
        if (LambdaFilterCompiler.GetMemberPath(part, fact, skipNullableValue: true) is not { } path)
        {
            return;
        }
        if (LambdaFilterCompiler.TryFindByPath(kind, path, out property, isFileHash: out _))
        {
            found.Add(property);
            return;
        }
        var prefix = $"{path}.";
        foreach (var candidate in kind.Properties)
        {
            if (!candidate.IsClrMapped)
            {
                continue;
            }
            if (candidate.Name.StartsWith(prefix, StringComparison.Ordinal))
            {
                found.Add(candidate);
            }
        }
    }

    private static InvalidOperationException NewError(InputSchema input, LambdaExpression selection, string reason)
    {
        var rule = input.Rule.Name;
        var message = $"`{selection}` cannot say what invalidates input '{input.Name}' of rule '{rule}': {reason}.";
        return new InvalidOperationException(message);
    }
}

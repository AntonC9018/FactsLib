using System.Linq.Expressions;
using FactsLib.Native;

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
        if (LambdaFilterCompiler.GetMemberPath(part, fact, skipNullableValue: true) is { } path)
        {
            var properties = FindByPath(kind, path, isFileHash: out _);
            found.AddRange(properties);
        }
    }

    /// <summary>
    /// Finds the property that is missing exactly if an object is null. Returns null if each of its properties may be
    /// missing.
    /// </summary>
    /// <param name="properties">The properties of the object.</param>
    /// <param name="path">The path of the object, such as "Key".</param>
    /// <param name="type">The type of the object.</param>
    internal static PropertySchema? FindRequiredPart(IReadOnlyList<PropertySchema> properties, string path, Type type)
    {
        if (CompositeLayout.FindRequiredLeaf(type) is not { } part)
        {
            return null;
        }
        return properties.Single(property => property.Name == $"{path}.{part}");
    }

    /// <summary>
    /// Returns the property of a member, or all those of an object such as a key. The hash of a file is found as the
    /// file.
    /// </summary>
    internal static IReadOnlyList<PropertySchema> FindByPath(KindSchema kind, string path, out bool isFileHash)
    {
        if (LambdaFilterCompiler.TryFindByPath(kind, path, out var property, out isFileHash))
        {
            return [property];
        }
        var prefix = $"{path}.";
        return kind.Properties
            .Where(static candidate => candidate.IsClrMapped)
            .Where(candidate => candidate.Name.StartsWith(prefix, StringComparison.Ordinal))
            .ToList();
    }

    /// <summary>Finds the property that a pick such as <c>s => s.SubmittedAt</c> compares.</summary>
    internal static PropertySchema FindSingle(InputSchema input, LambdaExpression selection)
    {
        var found = new List<PropertySchema>();
        AddProperties(input.Kind, selection.Body, selection.Parameters[0], found);
        var path = LambdaFilterCompiler.GetMemberPath(selection.Body, selection.Parameters[0], skipNullableValue: true);
        // An object with a single property is not that property, and a hash of a file is found as the file.
        if (found is [{ Descriptor.Type: not FactsType.File } property])
        {
            if (path is null || path == property.Name)
            {
                return property;
            }
        }
        var message = $"`{selection}` must name one property of '{input.Kind.Name}', to pick input '{input.Name}' of rule '{input.Rule.Name}'.";
        throw new ArgumentException(message);
    }

    private static InvalidOperationException NewError(InputSchema input, LambdaExpression selection, string reason)
    {
        var rule = input.Rule.Name;
        var message = $"`{selection}` cannot say what invalidates input '{input.Name}' of rule '{rule}': {reason}.";
        return new InvalidOperationException(message);
    }
}

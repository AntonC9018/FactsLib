using System.Linq.Expressions;
using FactsLib.Native;

namespace FactsLib;

/// <summary>Reads the conditions in a lambda such as <c>(inputs, page) => page.Key.Pdf == inputs.Pdf.Path</c>.</summary>
internal sealed class LookupConditionReader
{
    private readonly InputSchema _input;
    private readonly LambdaExpression _lambda;
    /// <summary>The set whose fact is the first parameter, or null if that is all inputs.</summary>
    private readonly InputSchema? _set;
    private readonly ParameterExpression _earlier;
    private readonly ParameterExpression _fact;
    private readonly List<LookupCondition> _conditions = [];

    private LookupConditionReader(InputSchema input, LambdaExpression lambda, InputSchema? set)
    {
        _input = input;
        _lambda = lambda;
        _set = set;
        _earlier = lambda.Parameters[0];
        _fact = lambda.Parameters[1];
    }

    internal static IReadOnlyList<LookupCondition> ReadWhere(InputSchema input, LambdaExpression lambda)
    {
        var reader = new LookupConditionReader(input: input, lambda, set: null);
        reader.AddConditions(lambda.Body);
        return reader._conditions;
    }

    /// <summary>
    /// Reads the condition of a match, whose first parameter is a fact of an earlier set. Null checks of the fact to
    /// find are not about the match, and are returned as well.
    /// </summary>
    internal static IReadOnlyList<LookupCondition> ReadMatch(InputSchema input, InputSchema set, LambdaExpression lambda)
    {
        var reader = new LookupConditionReader(input: input, lambda, set: set);
        reader.AddConditions(lambda.Body);
        if (!reader._conditions.Any(static condition => condition is SourceCondition))
        {
            throw reader.NewError($"it does not compare the fact to find with one of '{set.Name}'");
        }
        return reader._conditions;
    }

    /// <summary>Checks that two properties can be compared in a condition.</summary>
    /// <returns>Why they cannot, or null.</returns>
    internal static string? FindMismatch(PropertySchema searched, PropertySchema source)
    {
        if (searched.ClrType != source.ClrType)
        {
            return $"'{searched.Name}' has the type {searched.ClrType.Name}, but '{source.Name}' has {source.ClrType.Name}";
        }
        return null;
    }

    private void AddConditions(Expression expression)
    {
        switch (expression)
        {
            case BinaryExpression { NodeType: ExpressionType.AndAlso } and:
                AddConditions(and.Left);
                AddConditions(and.Right);
                return;
            case BinaryExpression { NodeType: ExpressionType.Equal } equal:
                AddComparison(equal, Comparison.Equal);
                return;
            case BinaryExpression { NodeType: ExpressionType.NotEqual } notEqual:
                AddComparison(notEqual, Comparison.NotEqual);
                return;
            default:
                const string supported = "Only those can be used, joined with `&&`";
                throw NewError($"'{expression}' is not a comparison with `==` or `!=`. {supported}");
        }
    }

    private void AddComparison(BinaryExpression expression, Comparison comparison)
    {
        if (Uses(expression.Left, _fact) && Uses(expression.Right, _fact))
        {
            throw NewError($"'{expression.Left}' and '{expression.Right}' both use the fact to find");
        }
        if (Uses(expression.Left, _fact))
        {
            AddSearched(expression, comparison, searched: expression.Left, other: expression.Right);
        }
        else if (Uses(expression.Right, _fact))
        {
            AddSearched(expression, comparison, searched: expression.Right, other: expression.Left);
        }
        else
        {
            AddSourceNullCheck(expression, comparison);
        }
    }

    private void AddSearched(
        BinaryExpression expression,
        Comparison comparison,
        Expression searched,
        Expression other)
    {
        if (Uses(other, _earlier))
        {
            AddSource(expression, FindSearched(searched), comparison, other);
            return;
        }
        if (LambdaFilterCompiler.Evaluate(other) is { } value)
        {
            AddConstant(FindSearched(searched), comparison, value);
            return;
        }
        var member = FindSearched(UnwrapForNull(searched));
        var property = RequireNullable(member);
        _conditions.Add(new NullCondition(property, comparison));
    }

    /// <summary>Leaves out what does not change whether a value is null, such as a conversion to an object.</summary>
    private static Expression UnwrapForNull(Expression expression) =>
        LambdaFilterCompiler.UnwrapConvert(expression, comparingToNull: true)!;

    private void AddConstant(NamedMember searched, Comparison comparison, object value)
    {
        if (_set is not null)
        {
            throw NewError($"'{searched.Path}' is compared with a value. Use Where for that");
        }
        if (searched.Single is not { } property)
        {
            throw NewError($"'{searched.Path}' is an object. Compare each of its properties with a value");
        }
        if (!LambdaFilterCompiler.TryConvertValue(property, searched.IsFileHash, value, out var converted))
        {
            throw NewNotComparableError(property);
        }
        _conditions.Add(new ConstantCondition(property, comparison, converted));
    }

    private void AddSourceNullCheck(BinaryExpression expression, Comparison comparison)
    {
        var (source, other) = Uses(expression.Left, _earlier)
            ? (expression.Left, expression.Right)
            : (expression.Right, expression.Left);
        var usesOneEarlier = Uses(source, _earlier) && !Uses(other, _earlier);
        if (!usesOneEarlier || LambdaFilterCompiler.Evaluate(other) is not null)
        {
            const string supported = "Without it, a property of an earlier fact can only be compared with null";
            throw NewError($"'{expression}' does not use the fact to find. {supported}");
        }
        var (input, member) = FindSource(UnwrapForNull(source));
        var property = RequireNullable(member);
        _conditions.Add(new SourceNullCondition(input, property, comparison));
    }

    /// <summary>
    /// Finds the property that is null exactly if the member is. An object has none of its properties if it is null.
    /// </summary>
    private PropertySchema RequireNullable(NamedMember member)
    {
        if (member.Single is not { } property)
        {
            if (PropertySelection.FindRequiredPart(member.Properties, member.Path, member.Type) is not { } part)
            {
                throw NewError($"every property of '{member.Path}' may be null. Compare those with null instead");
            }
            property = part;
        }
        if (!property.IsOptional)
        {
            throw NewError($"'{member.Path}' always has a value, so it cannot be compared with null");
        }
        return property;
    }

    private void AddSource(
        BinaryExpression expression,
        NamedMember searched,
        Comparison comparison,
        Expression other)
    {
        var (source, member) = FindSource(other);
        if (searched.IsFileHash != member.IsFileHash)
        {
            throw NewError("the hash of a file can only be compared with that of another file");
        }
        if (searched.Single is { } property && member.Single is { } sourceProperty)
        {
            if (!searched.IsFileHash)
            {
                RequireComparable(property);
            }
            AddSourceCondition(searched: property, comparison, source, sourceProperty: sourceProperty);
            return;
        }
        if (searched.Type != member.Type)
        {
            throw NewError($"'{searched.Path}' has the type {searched.Type.Name}, but '{member.Path}' has {member.Type.Name}");
        }
        if (expression.Method is null && !searched.Type.IsValueType)
        {
            const string fix = "Make it a record, or compare each of its properties";
            throw NewError($"C# compares {searched.Type.Name} by reference. {fix}");
        }
        if (comparison == Comparison.NotEqual && searched.Properties.Count > 1)
        {
            const string reason = "Objects with several properties differ if one of them does, and conditions cannot be joined with `||`";
            throw NewError($"'{searched.Path}' cannot be compared with `!=`. {reason}");
        }
        var sourceProperties = member.Properties.ToDictionary(
            keySelector: property => property.Name[member.Path.Length..],
            elementSelector: static property => property,
            comparer: StringComparer.Ordinal);
        foreach (var part in searched.Properties)
        {
            var name = part.Name[searched.Path.Length..];
            if (!sourceProperties.TryGetValue(name, out var sourcePart))
            {
                throw NewError($"'{member.Path}' has no property for '{part.Name}'");
            }
            RequireComparable(part);
            AddSourceCondition(searched: part, comparison, source, sourceProperty: sourcePart);
        }
    }

    private void AddSourceCondition(
        PropertySchema searched,
        Comparison comparison,
        InputSchema source,
        PropertySchema sourceProperty)
    {
        if (FindMismatch(searched: searched, source: sourceProperty) is { } mismatch)
        {
            throw NewError(mismatch);
        }
        var condition = new SourceCondition(
            Searched: searched,
            comparison,
            source,
            SourceProperty: sourceProperty);
        _conditions.Add(condition);
    }

    private void RequireComparable(PropertySchema property)
    {
        if (property.Descriptor.Type == FactsType.File || property.ClrType == typeof(byte[]))
        {
            throw NewNotComparableError(property);
        }
    }

    private ArgumentException NewNotComparableError(PropertySchema property)
    {
        var reason = property.ClrType == typeof(byte[])
            ? "C# compares arrays by reference. Add a property with the hash of its content, and compare that"
            : "Files are compared by their hash";
        return NewError($"'{property.Name}' cannot be compared. {reason}");
    }

    private NamedMember FindSearched(Expression expression) => FindFactMember(_input.Kind, _fact, expression);

    /// <summary>Finds a property or an object that an expression reads from a fact.</summary>
    private NamedMember FindFactMember(KindSchema kind, ParameterExpression fact, Expression expression)
    {
        if (LambdaFilterCompiler.TryReadExtraProperty(
            expr: expression,
            skipNullableValue: true,
            receiver: out var receiver,
            id: out var id,
            isFileHash: out var isFileHash))
        {
            if (receiver == fact)
            {
                return FindExtra(kind, id, isFileHash);
            }
        }
        var path = LambdaFilterCompiler.GetMemberPath(expression, fact, skipNullableValue: true);
        return FindMember(kind, path, expression);
    }

    private SourceMember FindSource(Expression expression)
    {
        if (_set is not null)
        {
            return new SourceMember(_set, FindFactMember(_set.Kind, _earlier, expression));
        }
        if (LambdaFilterCompiler.TryReadExtraProperty(
            expr: expression,
            skipNullableValue: true,
            receiver: out var receiver,
            id: out var id,
            isFileHash: out var isFileHash))
        {
            if (LambdaFilterCompiler.GetMemberPath(receiver, _earlier, skipNullableValue: true) is { } inputName)
            {
                var input = FindInput(inputName, receiver);
                return new SourceMember(input, FindExtra(input.Kind, id, isFileHash));
            }
        }
        var path = LambdaFilterCompiler.GetMemberPath(expression, _earlier, skipNullableValue: true);
        if (path?.IndexOf('.') is not (> 0 and var end))
        {
            throw NewError($"'{expression}' is not a property of an input");
        }
        var source = FindInput(path[..end], expression);
        var member = FindMember(source.Kind, path[(end + 1)..], expression);
        return new SourceMember(source, member);
    }

    private NamedMember FindExtra(KindSchema kind, Expression id, bool isFileHash)
    {
        if (Uses(id, _fact) || Uses(id, _earlier))
        {
            throw NewError($"'{id}' must not depend on a fact");
        }
        if (!LambdaFilterCompiler.TryExtractPropertyId(id, kind, out var property))
        {
            throw NewError($"'{id}' is not a property id");
        }
        return new NamedMember(property.Name, [property], property.ClrType, isFileHash);
    }

    private InputSchema FindInput(string name, Expression expression)
    {
        if (_input.FindEarlier(name) is not { } source)
        {
            throw NewError($"'{expression}' uses the input '{name}', which must be declared before '{_input.Name}'");
        }
        if (source.IsSet)
        {
            throw NewError($"'{expression}' uses the set '{name}'. Use Match to compare with its facts");
        }
        return source;
    }

    private NamedMember FindMember(KindSchema kind, string? path, Expression expression)
    {
        if (path is null)
        {
            throw NewError($"'{expression}' is not a property of '{kind.Name}'");
        }
        var properties = PropertySelection.FindByPath(kind, path, out var isFileHash);
        if (properties is [])
        {
            throw NewError($"'{expression}' is not a property of '{kind.Name}'");
        }
        var type = Nullable.GetUnderlyingType(expression.Type) ?? expression.Type;
        var member = new NamedMember(path, properties, type, isFileHash);
        if (member.Single is null)
        {
            // Otherwise the condition would not compare all of the object.
            if (properties.Count != CompositeLayout.GetLeafCount(type))
            {
                throw NewError($"not all members of '{expression}' are declared as properties of '{kind.Name}'");
            }
        }
        return member;
    }

    private static bool Uses(Expression expression, ParameterExpression parameter) =>
        LambdaFilterCompiler.ContainsParameter(expression, parameter);

    private ArgumentException NewError(string reason)
    {
        var message = $"`{_lambda}` cannot be a condition of input '{_input.Name}' of rule '{_input.Rule.Name}': {reason}.";
        return new ArgumentException(message);
    }

    /// <param name="Source">The input.</param>
    /// <param name="Member">The member of its fact.</param>
    private readonly record struct SourceMember(InputSchema Source, NamedMember Member);

    /// <summary>A member, which has several properties if it is an object, such as a key.</summary>
    private readonly record struct NamedMember(
        string Path,
        IReadOnlyList<PropertySchema> Properties,
        Type Type,
        bool IsFileHash)
    {
        /// <summary>The property, unless the member is an object.</summary>
        internal PropertySchema? Single =>
            Properties is [var property] && (IsFileHash || property.Name == Path) ? property : null;
    }
}

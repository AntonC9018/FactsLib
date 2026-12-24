using System.Linq.Expressions;
using FactsLib.Native;

namespace FactsLib;

/// <summary>Reads the conditions in a lambda such as <c>(i, s) => s.Student == i.Student.Id</c>.</summary>
internal sealed class LookupConditionReader
{
    private readonly InputSchema _input;
    private readonly LambdaExpression _lambda;
    private readonly ParameterExpression _inputs;
    private readonly ParameterExpression _fact;
    private readonly List<LookupCondition> _conditions = [];

    private LookupConditionReader(InputSchema input, LambdaExpression lambda)
    {
        _input = input;
        _lambda = lambda;
        _inputs = lambda.Parameters[0];
        _fact = lambda.Parameters[1];
    }

    internal static IReadOnlyList<LookupCondition> Read(InputSchema input, LambdaExpression lambda)
    {
        var reader = new LookupConditionReader(input, lambda);
        reader.AddConditions(lambda.Body);
        return reader._conditions;
    }

    /// <summary>Checks that two properties can be equal in a condition.</summary>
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
        if (expression is BinaryExpression { NodeType: ExpressionType.AndAlso } and)
        {
            AddConditions(and.Left);
            AddConditions(and.Right);
            return;
        }
        if (expression is not BinaryExpression { NodeType: ExpressionType.Equal } equal)
        {
            throw NewError($"'{expression}' is not a comparison with `==`. Only those can be used, joined with `&&`");
        }
        if (Uses(equal.Left, _fact))
        {
            AddComparison(searched: equal.Left, other: equal.Right);
        }
        else
        {
            AddComparison(searched: equal.Right, other: equal.Left);
        }
    }

    private void AddComparison(Expression searched, Expression other)
    {
        if (!Uses(searched, _fact))
        {
            throw NewError($"'{searched}' and '{other}' do not use the fact to find");
        }
        if (Uses(other, _fact))
        {
            throw NewError($"'{searched}' and '{other}' both use the fact to find");
        }
        var member = FindSearched(searched);
        if (Uses(other, _inputs))
        {
            AddSource(member, other);
        }
        else
        {
            AddConstant(member, other);
        }
    }

    private void AddConstant(NamedMember searched, Expression constant)
    {
        if (LambdaFilterCompiler.Evaluate(constant) is not { } value)
        {
            throw NewError($"'{constant}' is null, and a missing value matches nothing");
        }
        if (searched.Single is not { } property)
        {
            throw NewError($"'{searched.Path}' has several properties. Compare each of them with a value");
        }
        if (!LambdaFilterCompiler.TryConvertValue(property, searched.IsFileHash, value, out var converted))
        {
            throw NewNotComparableError(property);
        }
        var condition = new ConstantCondition(property, converted);
        _conditions.Add(condition);
    }

    private void AddSource(NamedMember searched, Expression other)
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
            AddSourceCondition(searched: property, source, sourceProperty: sourceProperty);
            return;
        }
        // Both have the same class, since C# would not compare them otherwise.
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
            if (part.IsOptional || sourcePart.IsOptional)
            {
                throw NewError($"'{part.Name}' may be missing, and a missing value matches nothing. Compare the properties one by one");
            }
            AddSourceCondition(searched: part, source, sourceProperty: sourcePart);
        }
    }

    private void AddSourceCondition(PropertySchema searched, InputSchema source, PropertySchema sourceProperty)
    {
        if (FindMismatch(searched: searched, source: sourceProperty) is { } mismatch)
        {
            throw NewError(mismatch);
        }
        var condition = new SourceCondition(Searched: searched, source, SourceProperty: sourceProperty);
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
        return NewError($"'{property.Name}' cannot be compared with `==`. Files are compared by their hash");
    }

    private NamedMember FindSearched(Expression expression)
    {
        if (LambdaFilterCompiler.TryReadExtraProperty(
            expr: expression,
            receiver: out var receiver,
            id: out var id,
            isFileHash: out var isFileHash))
        {
            if (receiver == _fact)
            {
                return FindExtra(_input.Kind, id, isFileHash);
            }
        }
        var path = LambdaFilterCompiler.GetMemberPath(expression, _fact, skipNullableValue: true);
        return FindMember(_input.Kind, path, expression);
    }

    private SourceMember FindSource(Expression expression)
    {
        if (LambdaFilterCompiler.TryReadExtraProperty(
            expr: expression,
            receiver: out var receiver,
            id: out var id,
            isFileHash: out var isFileHash))
        {
            if (LambdaFilterCompiler.GetMemberPath(receiver, _inputs, skipNullableValue: true) is { } inputName)
            {
                var input = FindInput(inputName, receiver);
                return new SourceMember(input, FindExtra(input.Kind, id, isFileHash));
            }
        }
        var path = LambdaFilterCompiler.GetMemberPath(expression, _inputs, skipNullableValue: true);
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
        if (Uses(id, _fact) || Uses(id, _inputs))
        {
            throw NewError($"'{id}' must not depend on a fact");
        }
        if (!LambdaFilterCompiler.TryExtractPropertyId(id, kind, out var property))
        {
            throw NewError($"'{id}' is not a property id");
        }
        return new NamedMember(property.Name, [property], isFileHash);
    }

    private InputSchema FindInput(string name, Expression expression)
    {
        var source = _input.Rule.Inputs.FirstOrDefault(input => input.Name == name);
        if (source is null || !_input.CanUse(source))
        {
            throw NewError($"'{expression}' uses the input '{name}', which must be declared before '{_input.Name}'");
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
        var member = new NamedMember(path, properties, isFileHash);
        if (member.Single is null)
        {
            var type = Nullable.GetUnderlyingType(expression.Type) ?? expression.Type;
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
        bool IsFileHash)
    {
        /// <summary>The property, unless the member is an object.</summary>
        internal PropertySchema? Single =>
            Properties is [var property] && (IsFileHash || property.Name == Path) ? property : null;
    }
}

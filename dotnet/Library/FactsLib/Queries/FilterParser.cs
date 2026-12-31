using System.Linq.Expressions;
using FactsLib.Generated;

namespace FactsLib;

/// <summary>Reads a lambda that takes a fact and values into steps, which only need the values.</summary>
/// <typeparam name="TValues">The type of the only value, or a tuple of them.</typeparam>
internal sealed class FilterParser<TValues>
{
    private readonly ParameterExpression _fact;
    private readonly InputSchema? _anchor;
    private readonly ParameterExpression _values = Expression.Parameter(typeof(TValues), name: "values");
    private readonly List<FilterStep<TValues>> _steps = [];

    private FilterParser(ParameterExpression fact, InputSchema? anchor)
    {
        _fact = fact;
        _anchor = anchor;
    }

    internal static FilterShape<TValues> Parse(LambdaExpression filter)
    {
        ArgumentNullException.ThrowIfNull(filter);
        var parser = new FilterParser<TValues>(filter.Parameters[0], anchor: null);
        var condition = parser.ReplaceValues(filter);
        parser.ReadCondition(condition);
        return parser.NewShape();
    }

    /// <summary>Compares each of the properties with the value of the same position.</summary>
    /// <param name="anchor">Set if the lambdas take the inputs of a rule. They can then only use its key.</param>
    /// <param name="properties">Lambdas that return a property.</param>
    internal static FilterShape<TValues> ParseProperties(
        InputSchema? anchor,
        params ReadOnlySpan<LambdaExpression> properties)
    {
        ArgumentNullException.ThrowIfNull(properties[0]);
        var fact = properties[0].Parameters[0];
        var parser = new FilterParser<TValues>(fact, anchor);
        for (var i = 0; i < properties.Length; i++)
        {
            var property = properties[i];
            ArgumentNullException.ThrowIfNull(property);
            var replacements = new Dictionary<ParameterExpression, Expression>
            {
                [property.Parameters[0]] = fact,
            };
            var searched = new ParameterReplacer(replacements).Visit(property.Body);
            var value = parser.GetValue(index: i, count: properties.Length);
            parser.AddComparison(searched: searched, value: value);
            if (i > 0)
            {
                parser._steps.Add(new JoinStep<TValues>(isAnd: true));
            }
        }
        return parser.NewShape();
    }

    private ParsedFilterShape<TValues> NewShape() => new([.. _steps]);

    /// <summary>Returns the condition, with all its values read from one parameter.</summary>
    private Expression ReplaceValues(LambdaExpression filter)
    {
        var replacements = new Dictionary<ParameterExpression, Expression>();
        var count = filter.Parameters.Count - 1;
        for (var i = 0; i < count; i++)
        {
            var value = GetValue(index: i, count: count);
            replacements.Add(filter.Parameters[i + 1], value);
        }
        return new ParameterReplacer(replacements).Visit(filter.Body);
    }

    private Expression GetValue(int index, int count) =>
        count == 1 ? _values : Expression.Field(_values, $"Item{index + 1}");

    private void ReadCondition(Expression condition)
    {
        switch (condition)
        {
            case UnaryExpression { NodeType: ExpressionType.Not } negation:
                ReadCondition(negation.Operand);
                _steps.Add(new NotStep<TValues>());
                return;
            case BinaryExpression { NodeType: ExpressionType.AndAlso or ExpressionType.OrElse } joined:
                ReadCondition(joined.Left);
                ReadCondition(joined.Right);
                _steps.Add(new JoinStep<TValues>(isAnd: joined.NodeType == ExpressionType.AndAlso));
                return;
            case BinaryExpression { NodeType: ExpressionType.Equal or ExpressionType.NotEqual } comparison:
                ReadComparison(comparison);
                if (comparison.NodeType == ExpressionType.NotEqual)
                {
                    _steps.Add(new NotStep<TValues>());
                }
                return;
            default:
                throw NewError(condition, "only `==` and `!=` are supported, joined with `&&`, `||` and `!`");
        }
    }

    private void ReadComparison(BinaryExpression comparison)
    {
        var isLeftFact = LambdaFilterCompiler.ContainsParameter(comparison.Left, _fact);
        var isRightFact = LambdaFilterCompiler.ContainsParameter(comparison.Right, _fact);
        if (isLeftFact == isRightFact)
        {
            var reason = isLeftFact ? "both sides use the fact" : "it does not use the fact";
            throw NewError(comparison, reason);
        }

        var searched = isLeftFact ? comparison.Left : comparison.Right;
        var value = isLeftFact ? comparison.Right : comparison.Left;
        AddComparison(searched: searched, value: value);
    }

    private void AddComparison(Expression searched, Expression value)
    {
        var isNullCheck = LambdaFilterCompiler.IsNullLiteral(value);
        var member = LambdaFilterCompiler.UnwrapConvert(searched, comparingToNull: isNullCheck)!;
        if (LambdaFilterCompiler.GetMemberPath(member, _fact, skipNullableValue: false) is not { } path)
        {
            throw NewError(searched, "it is not a property of the fact");
        }

        if (isNullCheck)
        {
            var part = FindRequiredPart(member, path);
            var missing = FindInFact(member, part);
            _steps.Add(new MissingStep<TValues>(missing));
            return;
        }
        if (IsFileHash(member))
        {
            path = path[..path.LastIndexOf('.')];
        }
        else
        {
            RequireComparable(member);
        }
        var property = FindInFact(member, path);
        var step = NewComparison(property, member: member, value: value);
        _steps.Add(step);
    }

    /// <summary>Returns the path of a property from its fact, if the lambda takes the inputs of a rule.</summary>
    private string FindInFact(Expression member, string path)
    {
        if (_anchor is not { } anchor)
        {
            return path;
        }
        var prefix = $"{anchor.Name}.";
        if (path.StartsWith(prefix, StringComparison.Ordinal))
        {
            var name = path[prefix.Length..];
            var isKnown = anchor.Kind.TryGetProperty(name, out var property);
            if (isKnown && property.IsKey)
            {
                return name;
            }
        }
        throw NewError(member, $"jobs can only be found by the key of `{anchor.Name}`, the anchor of the rule");
    }

    /// <summary>Returns the property that is missing exactly if a member is null, which can be an object.</summary>
    private static string FindRequiredPart(Expression member, string path)
    {
        var type = GetCoreType(member);
        if (IsFile(type) || PropertyCodec.Find(type) is not null)
        {
            return path;
        }
        if (CompositeLayout.FindRequiredLeaf(type) is not { } part)
        {
            throw NewError(member, "each of its properties may be null. Compare those with `null` instead");
        }
        return $"{path}.{part}";
    }

    private static void RequireComparable(Expression member)
    {
        var type = GetCoreType(member);
        if (IsFile(type))
        {
            throw NewError(member, "files are compared by their hash");
        }
        if (PropertyCodec.Find(type) is null)
        {
            throw NewError(member, "it is an object. Compare each of its properties with a value");
        }
    }

    private FilterStep<TValues> NewComparison(string path, Expression member, Expression value)
    {
        // C# compares enums as integers, which only the property still tells apart.
        var original = LambdaFilterCompiler.UnwrapConvert(value, comparingToNull: false)!;
        var type = GetCoreType(original);
        var memberType = GetCoreType(member);
        var isNullable = Nullable.GetUnderlyingType(original.Type) is not null;
        if (memberType.IsEnum && Enum.GetUnderlyingType(memberType) == type)
        {
            type = memberType;
            var target = isNullable ? typeof(Nullable<>).MakeGenericType(type) : type;
            original = Expression.Convert(original, target);
        }
        if (PropertyCodec.Find(type) is null)
        {
            throw NewError(value, $"a property cannot be compared with a value of the type {type.Name}");
        }

        var read = Expression.Lambda(original, _values);
        var step = isNullable ? typeof(NullableEqualsStep<,>) : typeof(EqualsStep<,>);
        var stepType = step.MakeGenericType(typeof(TValues), type);
        return (FilterStep<TValues>) Activator.CreateInstance(stepType, path, read.Compile())!;
    }

    private static bool IsFileHash(Expression member)
    {
        return member is MemberExpression { Member: { Name: nameof(FactFile.Hash) } hash }
            && hash.DeclaringType == typeof(FactFile);
    }

    private static bool IsFile(Type type) => type == typeof(FactFile) || type == typeof(byte[]);

    private static Type GetCoreType(Expression expression) =>
        Nullable.GetUnderlyingType(expression.Type) ?? expression.Type;

    private static ArgumentException NewError(Expression part, string reason)
    {
        var message = $"The engine cannot check `{part}`: {reason}.";
        return new ArgumentException(message: message, paramName: "filter");
    }

    private sealed class ParameterReplacer(Dictionary<ParameterExpression, Expression> replacements) : ExpressionVisitor
    {
        protected override Expression VisitParameter(ParameterExpression node) =>
            replacements.GetValueOrDefault(node, defaultValue: node);
    }
}

internal sealed class ParsedFilterShape<TValues>(FilterStep<TValues>[] steps) : FilterShape<TValues>
{
    public override bool UsesOnlyKey =>
        throw new InvalidOperationException("Which properties are the key is only known once the filter is used.");

    public override void Write(TValues values, FilterWriter target)
    {
        foreach (var step in steps)
        {
            step.Write(values, target);
        }
    }
}

internal abstract class FilterStep<TValues>
{
    internal abstract void Write(TValues values, FilterWriter target);
}

internal sealed class NotStep<TValues> : FilterStep<TValues>
{
    internal override void Write(TValues values, FilterWriter target) => target.Not();
}

internal sealed class JoinStep<TValues>(bool isAnd) : FilterStep<TValues>
{
    internal override void Write(TValues values, FilterWriter target)
    {
        if (isAnd)
        {
            target.And();
        }
        else
        {
            target.Or();
        }
    }
}

internal sealed class MissingStep<TValues>(string property) : FilterStep<TValues>
{
    internal override void Write(TValues values, FilterWriter target) => target.IsMissing(property);
}

internal sealed class EqualsStep<TValues, T>(string property, Func<TValues, T> read) : FilterStep<TValues>
{
    internal override void Write(TValues values, FilterWriter target) => target.EqualTo(property, read(values));
}

internal sealed class NullableEqualsStep<TValues, T>(string property, Func<TValues, T?> read) : FilterStep<TValues>
    where T : struct
{
    internal override void Write(TValues values, FilterWriter target) => target.EqualTo(property, read(values));
}

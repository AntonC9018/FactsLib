using System.Globalization;
using System.Linq.Expressions;
using System.Reflection;
using FactsLib.Native;

namespace FactsLib;

/// <param name="Pushable">What the engine checks. Null accepts every fact.</param>
/// <param name="Residual">What the engine cannot check. Null accepts every fact.</param>
/// <param name="ResidualUsesOnlyKey">Whether the residual can be checked with only the key of a fact.</param>
internal readonly record struct CompiledLambdaFilter<TFact>(
    FilterNode? Pushable,
    Func<Accessor<TFact>, bool>? Residual,
    bool ResidualUsesOnlyKey) where TFact : notnull
{
    /// <summary>Returns the residual for manual entries. If it needs more than the key, no retraction matches.</summary>
    internal Func<ManualEntry<TFact>, bool>? GetEntryFilter()
    {
        if (Residual is not { } matches)
        {
            return null;
        }
        if (ResidualUsesOnlyKey)
        {
            return entry => matches(entry.Key);
        }
        return entry => entry.Fact is { } fact && matches(fact);
    }
}

internal static class LambdaFilterCompiler
{
    internal static CompiledLambdaFilter<TFact> Compile<TFact>(
        KindSchema kind,
        Expression<Func<TFact, bool>> expression) where TFact : notnull
    {
        var param = expression.Parameters[0];
        var conjuncts = new List<Expression>();
        CollectAndConjuncts(expression.Body, conjuncts);

        FilterNode? pushable = null;
        var residuals = new List<Expression>();

        foreach (var conjunct in conjuncts)
        {
            if (TryBuildPushable(conjunct, param, kind, out var node))
            {
                if (pushable is null)
                {
                    pushable = node;
                }
                else
                {
                    pushable = new BinaryFilterNode(left: pushable, right: node, isAnd: true);
                }
            }
            else
            {
                residuals.Add(conjunct);
            }
        }

        if (residuals.Count == 0)
        {
            return new CompiledLambdaFilter<TFact>(pushable, Residual: null, ResidualUsesOnlyKey: true);
        }

        var residualBody = residuals[0];
        for (var i = 1; i < residuals.Count; i++)
        {
            residualBody = Expression.AndAlso(left: residualBody, right: residuals[i]);
        }

        var accessorParam = Expression.Parameter(typeof(Accessor<TFact>), name: "accessor");
        var rewriter = new AccessorRewriter<TFact>(factParam: param, accessorParam: accessorParam, kind);
        var rewritten = rewriter.Visit(residualBody)!;
        var body = rewritten;
        if (rewriter.UsesFactValue)
        {
            var getValue = typeof(Accessor<TFact>).GetMethod(
                name: nameof(Accessor<TFact>.GetValue),
                bindingAttr: BindingFlags.Public | BindingFlags.Instance,
                types: Type.EmptyTypes)!;
            var assign = Expression.Assign(left: rewriter.FactVariable, right: Expression.Call(accessorParam, getValue));
            body = Expression.Block(variables: [rewriter.FactVariable], assign, rewritten);
        }
        var lambda = Expression.Lambda<Func<Accessor<TFact>, bool>>(body, accessorParam);
        var compiled = lambda.Compile();
        return new CompiledLambdaFilter<TFact>(pushable, compiled, rewriter.UsesOnlyKey);
    }

    private static void CollectAndConjuncts(Expression expr, List<Expression> target)
    {
        if (expr is BinaryExpression { NodeType: ExpressionType.AndAlso } and)
        {
            CollectAndConjuncts(and.Left, target);
            CollectAndConjuncts(and.Right, target);
            return;
        }
        target.Add(expr);
    }

    private static bool TryBuildPushable(
        Expression expr,
        ParameterExpression param,
        KindSchema kind,
        out FilterNode node)
    {
        node = null!;

        if (expr is BinaryExpression { NodeType: ExpressionType.AndAlso or ExpressionType.OrElse } combined)
        {
            if (TryBuildPushable(combined.Left, param, kind, out var left)
                && TryBuildPushable(combined.Right, param, kind, out var right))
            {
                var isAnd = combined.NodeType == ExpressionType.AndAlso;
                node = new BinaryFilterNode(left: left, right: right, isAnd: isAnd);
                return true;
            }
            return false;
        }

        if (expr is UnaryExpression { NodeType: ExpressionType.Not } not)
        {
            if (TryBuildPushable(not.Operand, param, kind, out var negated))
            {
                node = new NotFilterNode(negated);
                return true;
            }
            return false;
        }

        if (expr is not BinaryExpression { NodeType: ExpressionType.Equal or ExpressionType.NotEqual } comparison)
        {
            return false;
        }
        var isComparison =
            TryMatchComparison(propertySide: comparison.Left, valueSide: comparison.Right, param, kind, out node)
            || TryMatchComparison(propertySide: comparison.Right, valueSide: comparison.Left, param, kind, out node);
        if (isComparison && comparison.NodeType == ExpressionType.NotEqual)
        {
            node = new NotFilterNode(node);
        }
        return isComparison;
    }

    private static bool TryMatchComparison(
        Expression propertySide,
        Expression valueSide,
        ParameterExpression param,
        KindSchema kind,
        out FilterNode node)
    {
        node = null!;
        var comparingToNull = IsNullLiteral(valueSide);
        if (comparingToNull && FindRequiredPart(propertySide, param, kind) is { IsOptional: true } part)
        {
            node = new MissingFilterNode(part);
            return true;
        }
        if (!TryResolveProperty(
                propertySide,
                param,
                kind,
                comparingToNull: comparingToNull,
                out var property,
                isFileHash: out var isFileHash))
        {
            return false;
        }
        if (ContainsParameter(valueSide, param))
        {
            return false;
        }

        var value = Evaluate(valueSide);
        if (value is null)
        {
            if (!property.IsOptional)
            {
                return false;
            }
            node = new MissingFilterNode(property);
            return true;
        }

        if (TryConvertValue(property, isFileHash, value, out var converted))
        {
            node = new EqualsFilterNode(property, converted);
            return true;
        }
        return false;
    }

    /// <summary>Finds the property that is missing exactly if an object such as <c>page.Spare</c> is null.</summary>
    private static PropertySchema? FindRequiredPart(Expression expr, ParameterExpression param, KindSchema kind)
    {
        var member = UnwrapConvert(expr, comparingToNull: true);
        if (member is null || GetMemberPath(member, param, skipNullableValue: false) is not { } path)
        {
            return null;
        }
        var type = Nullable.GetUnderlyingType(member.Type) ?? member.Type;
        var properties = PropertySelection.FindByPath(kind, path, isFileHash: out _);
        if (properties is [] || PropertyCodec.Find(type) is not null)
        {
            return null;
        }
        if (PropertySelection.FindRequiredPart(properties, path, type) is { } part)
        {
            return part;
        }
        return null;
    }

    /// <summary>Converts a value that a property is compared with, unless the engine cannot compare it as C# does.</summary>
    internal static bool TryConvertValue(
        PropertySchema property,
        bool isFileHash,
        object value,
        out FactValue converted)
    {
        converted = default;
        if (isFileHash)
        {
            if (value is Hash<byte[]> fileHash)
            {
                converted = FactValue.FromHash(fileHash.ToNative());
                return true;
            }
            return false;
        }

        if (property.Descriptor.Type == FactsType.File || value is byte[])
        {
            return false;
        }

        // C# compares enums as integers, and some of their types cannot be properties.
        if (property.Descriptor.Type == FactsType.Integer && FindSavedInteger(value) is { } integer)
        {
            value = integer;
        }

        if (PropertyCodec.Find(value.GetType()) is { } codec)
        {
            converted = codec.ToFactValueBoxed(value);
            return true;
        }

        return false;
    }

    /// <summary>Returns an integer of a type that no property has as it is saved, or null for another value.</summary>
    private static long? FindSavedInteger(object value)
    {
        return value switch
        {
            sbyte number => number,
            byte number => number,
            short number => number,
            ushort number => number,
            uint number => number,
            // Those above the range of long are saved as negative. Only an enum based on ulong has them: one with
            // another unsigned type is never negative, so it still differs from them.
            ulong number => unchecked((long) number),
            _ => null,
        };
    }

    /// <summary>Finds the arguments of a call to <c>Facts.GetValue</c>, or of one whose file hash is read.</summary>
    /// <param name="expr">What may be such a call.</param>
    /// <param name="skipNullableValue">Whether to leave out <see cref="Nullable{T}.Value" /> after the call.</param>
    /// <param name="receiver">The fact that it reads.</param>
    /// <param name="id">The property.</param>
    /// <param name="isFileHash">Whether it reads the hash of the file.</param>
    internal static bool TryReadExtraProperty(
        Expression expr,
        bool skipNullableValue,
        out Expression receiver,
        out Expression id,
        out bool isFileHash)
    {
        var unwrapped = UnwrapConvert(expr, comparingToNull: false);
        while (skipNullableValue && unwrapped is MemberExpression member && IsNullableValue(member))
        {
            unwrapped = UnwrapConvert(member.Expression, comparingToNull: false);
        }
        isFileHash = false;
        if (unwrapped is MemberExpression { Member.Name: nameof(FileContent.Hash) } hash
            && hash.Member.DeclaringType == typeof(FileContent))
        {
            isFileHash = true;
            unwrapped = UnwrapConvert(hash.Expression, comparingToNull: false);
        }
        if (unwrapped is MethodCallExpression call && IsFactsGetValueMethod(call))
        {
            receiver = UnwrapConvert(call.Arguments[0], comparingToNull: false)!;
            id = call.Arguments[1];
            return true;
        }
        receiver = null!;
        id = null!;
        return false;
    }

    private static bool IsFactsGetValueMethod(MethodCallExpression call)
    {
        if (call.Object is not null || call.Method.Name != "GetValue" || call.Arguments.Count != 2)
        {
            return false;
        }
        var declaring = call.Method.DeclaringType;
        if (declaring == typeof(Facts)
            || declaring == typeof(OptionalStructFacts)
            || declaring == typeof(OptionalClassFacts))
        {
            return true;
        }
        var outer = declaring?.DeclaringType;
        if (outer == typeof(OptionalStructFacts) || outer == typeof(OptionalClassFacts))
        {
            return true;
        }
        return false;
    }

    /// <summary>Finds the property that <paramref name="expr" /> reads from <paramref name="param" />.</summary>
    internal static bool TryResolveProperty(
        Expression expr,
        ParameterExpression param,
        KindSchema kind,
        out PropertySchema property) =>
        TryResolveProperty(expr, param, kind, comparingToNull: false, out property, isFileHash: out _);

    /// <summary>Returns a path such as "Key.Pdf", or null if the expression is not a member of the parameter.</summary>
    /// <param name="expr">The expression that names the member.</param>
    /// <param name="param">The fact.</param>
    /// <param name="skipNullableValue">
    /// Whether to leave out <see cref="Nullable{T}.Value" />, which no property has in its name. It throws if there
    /// is no value, so a condition must keep it.
    /// </param>
    internal static string? GetMemberPath(Expression expr, ParameterExpression param, bool skipNullableValue)
    {
        var parts = new Stack<string>();
        var current = UnwrapConvert(expr, comparingToNull: false);
        while (current is MemberExpression member)
        {
            if (!skipNullableValue || !IsNullableValue(member))
            {
                parts.Push(member.Member.Name);
            }
            current = UnwrapConvert(member.Expression, comparingToNull: false);
        }
        if (current != param || parts.Count == 0)
        {
            return null;
        }
        return string.Join(separator: '.', values: parts);
    }

    private static bool IsNullableValue(MemberExpression member)
    {
        return member.Member.Name == nameof(Nullable<int>.Value)
            && Nullable.GetUnderlyingType(member.Member.DeclaringType!) is not null;
    }

    private static bool TryResolveProperty(
        Expression expr,
        ParameterExpression param,
        KindSchema kind,
        bool comparingToNull,
        out PropertySchema property,
        out bool isFileHash)
    {
        property = null!;
        isFileHash = false;
        var unwrapped = UnwrapConvert(expr, comparingToNull);
        if (unwrapped is null)
        {
            return false;
        }

        if (TryReadExtraProperty(expr: unwrapped, skipNullableValue: false, receiver: out var receiver, id: out var id, isFileHash: out isFileHash)
            && receiver == param
            && !ContainsParameter(id, param)
            && TryExtractPropertyId(id, kind, out property))
        {
            return true;
        }

        if (GetMemberPath(unwrapped, param, skipNullableValue: false) is { } path
            && TryFindByPath(kind, path, out property, out isFileHash))
        {
            return true;
        }
        return false;
    }

    /// <summary>Finds the property of a member. The hash of a file is found as the file.</summary>
    internal static bool TryFindByPath(
        KindSchema kind,
        string fullName,
        out PropertySchema property,
        out bool isFileHash)
    {
        isFileHash = false;
        if (kind.TryGetProperty(fullName, out property) && property.IsClrMapped)
        {
            return true;
        }

        const string hashSuffix = ".Hash";
        if (fullName.EndsWith(hashSuffix, StringComparison.Ordinal)
            && kind.TryGetProperty(fullName[..^hashSuffix.Length], out property)
            && property.IsClrMapped
            && property.Descriptor.Type == FactsType.File)
        {
            isFileHash = true;
            return true;
        }

        return false;
    }

    internal static bool TryExtractPropertyId(Expression expr, KindSchema kind, out PropertySchema property)
    {
        property = null!;
        if (Evaluate(expr) is not IFactPropertyId id)
        {
            return false;
        }
        if (id.Property is { } candidate && ReferenceEquals(objA: candidate.Kind, objB: kind))
        {
            property = candidate;
            return true;
        }

        throw new ArgumentException("PropertyId in query expression does not belong to this fact kind.");
    }

    private static bool IsNullLiteral(Expression expr)
    {
        while (expr is UnaryExpression
            {
                NodeType: ExpressionType.Convert or ExpressionType.ConvertChecked,
                Method: null,
            } unary)
        {
            expr = unary.Operand;
        }
        if (expr is DefaultExpression)
        {
            var isNull = !expr.Type.IsValueType || Nullable.GetUnderlyingType(expr.Type) is not null;
            return isNull;
        }
        var isNullConstant = expr is ConstantExpression { Value: null };
        return isNullConstant;
    }

    /// <summary>Leaves out conversions after which values are equal exactly if they were before.</summary>
    internal static Expression? UnwrapConvert(Expression? expr, bool comparingToNull)
    {
        while (expr is UnaryExpression { NodeType: ExpressionType.Convert or ExpressionType.ConvertChecked } unary)
        {
            if (!IsPreservingEqualityConvert(unary, comparingToNull))
            {
                break;
            }
            expr = unary.Operand;
        }
        return expr;
    }

    private static bool IsPreservingEqualityConvert(UnaryExpression unary, bool comparingToNull)
    {
        if (unary.Method is not null)
        {
            return false;
        }
        var from = unary.Operand.Type;
        var to = unary.Type;
        if (from == to)
        {
            return true;
        }
        if (comparingToNull && to == typeof(object))
        {
            return true;
        }
        var fromUnderlying = Nullable.GetUnderlyingType(from);
        var toUnderlying = Nullable.GetUnderlyingType(to);
        var fromIsNullable = fromUnderlying is not null;
        var toIsNullable = toUnderlying is not null;
        if (fromIsNullable && !toIsNullable)
        {
            return false;
        }
        var fromCore = fromUnderlying ?? from;
        var toCore = toUnderlying ?? to;
        if (fromCore == toCore)
        {
            return true;
        }
        if (fromCore.IsEnum && toCore.IsEnum)
        {
            return false;
        }
        var fromInteger = fromCore.IsEnum ? Enum.GetUnderlyingType(fromCore) : fromCore;
        var toInteger = toCore.IsEnum ? Enum.GetUnderlyingType(toCore) : toCore;
        var isPreserving = fromInteger == toInteger || IsWideningIntegerConversion(from: fromInteger, to: toInteger);
        return isPreserving;
    }

    private static bool IsWideningIntegerConversion(Type from, Type to)
    {
        if (from == typeof(sbyte))
        {
            if (to == typeof(short) || to == typeof(int) || to == typeof(long))
            {
                return true;
            }
            return false;
        }
        if (from == typeof(byte))
        {
            if (to == typeof(short) || to == typeof(ushort) || to == typeof(int))
            {
                return true;
            }
            if (to == typeof(uint) || to == typeof(long) || to == typeof(ulong))
            {
                return true;
            }
            return false;
        }
        if (from == typeof(short))
        {
            if (to == typeof(int) || to == typeof(long))
            {
                return true;
            }
            return false;
        }
        if (from == typeof(ushort))
        {
            if (to == typeof(int) || to == typeof(uint))
            {
                return true;
            }
            if (to == typeof(long) || to == typeof(ulong))
            {
                return true;
            }
            return false;
        }
        if (from == typeof(int))
        {
            if (to == typeof(long))
            {
                return true;
            }
            return false;
        }
        if (from == typeof(uint))
        {
            if (to == typeof(long) || to == typeof(ulong))
            {
                return true;
            }
            return false;
        }
        return false;
    }

    internal static bool ContainsParameter(Expression expr, ParameterExpression param)
    {
        var finder = new ParameterFinder(param);
        finder.Visit(expr);
        return finder.Found;
    }

    internal static object? Evaluate(Expression expr)
    {
        if (expr is ConstantExpression constant)
        {
            return constant.Value;
        }
        if (expr is UnaryExpression { NodeType: ExpressionType.Convert or ExpressionType.ConvertChecked } convert)
        {
            var inner = Evaluate(convert.Operand);
            if (inner is null)
            {
                if (!convert.Type.IsValueType || Nullable.GetUnderlyingType(convert.Type) is not null)
                {
                    return null;
                }
                var convertedNull = EvaluateCompiled(expr);
                return convertedNull;
            }
            if (convert.Method is null)
            {
                var target = Nullable.GetUnderlyingType(convert.Type) ?? convert.Type;
                if (target.IsInstanceOfType(inner))
                {
                    return inner;
                }
                if (target.IsEnum && Enum.GetUnderlyingType(target) == inner.GetType())
                {
                    return Enum.ToObject(target, inner);
                }
                var innerType = inner.GetType();
                if (innerType.IsEnum && Enum.GetUnderlyingType(innerType) == target)
                {
                    return Convert.ChangeType(inner, target, CultureInfo.InvariantCulture);
                }
            }
            var convertedValue = EvaluateCompiled(expr);
            return convertedValue;
        }
        if (expr is MemberExpression member)
        {
            if (member.Expression is ConstantExpression targetConst)
            {
                if (member.Member is FieldInfo field)
                {
                    var fieldValue = field.GetValue(targetConst.Value);
                    return fieldValue;
                }
                if (member.Member is PropertyInfo prop)
                {
                    var propValue = prop.GetValue(targetConst.Value);
                    return propValue;
                }
            }
        }
        var evaluated = EvaluateCompiled(expr);
        return evaluated;
    }

    private static object? EvaluateCompiled(Expression expr)
    {
        var boxed = Expression.Convert(expr, typeof(object));
        var compiled = Expression.Lambda<Func<object?>>(boxed)
            .Compile();
        return compiled();
    }

    private sealed class ParameterFinder(ParameterExpression target) : ExpressionVisitor
    {
        internal bool Found { get; private set; }

        protected override Expression VisitParameter(ParameterExpression node)
        {
            if (node == target)
            {
                Found = true;
            }
            return base.VisitParameter(node);
        }
    }

    private sealed class AccessorRewriter<TFact>(
        ParameterExpression factParam,
        ParameterExpression accessorParam,
        KindSchema kind) : ExpressionVisitor where TFact : notnull
    {
        internal ParameterExpression FactVariable { get; } = Expression.Variable(typeof(TFact), name: "fact");
        internal bool UsesFactValue { get; private set; }
        internal bool UsesOnlyKey { get; private set; } = true;

        /// <summary>
        /// Reads members of the key from the accessor, since there can be facts of which only the key is known.
        /// </summary>
        protected override Expression VisitMember(MemberExpression node)
        {
            if (GetMemberPath(node, factParam, skipNullableValue: false) is { } path
                && FindKeyMember(path) is { } position)
            {
                var read = typeof(Accessor<TFact>)
                    .GetMethod(nameof(Accessor<TFact>.ReadMember), BindingFlags.Instance | BindingFlags.NonPublic)!
                    .MakeGenericMethod(node.Type);
                var pathArgument = Expression.Constant(path);
                var positionArgument = Expression.Constant(position);
                return Expression.Call(accessorParam, read, pathArgument, positionArgument);
            }
            return base.VisitMember(node);
        }

        /// <summary>
        /// Returns the position of the first property of a member, or null if it is no property, or has others than
        /// those of the key.
        /// </summary>
        private int? FindKeyMember(string path)
        {
            int? first = null;
            foreach (var property in kind.AllProperties)
            {
                var isPart = property.Name == path
                    || property.Name.StartsWith($"{path}.", StringComparison.Ordinal);
                if (!isPart || !property.IsClrMapped)
                {
                    continue;
                }
                if (!property.IsKey)
                {
                    return null;
                }
                first ??= property.Index;
            }
            return first;
        }

        protected override Expression VisitMethodCall(MethodCallExpression node)
        {
            if (IsFactsGetValueMethod(node))
            {
                var receiver = UnwrapConvert(node.Arguments[0], comparingToNull: false);
                var isMatch = receiver == factParam && !ContainsParameter(node.Arguments[1], factParam);
                if (isMatch && TryExtractPropertyId(node.Arguments[1], kind, out var property))
                {
                    UsesOnlyKey &= property.IsKey;
                    var propType = node.Arguments[1].Type;
                    var def = propType.GetGenericTypeDefinition();
                    if (def == typeof(PropertyId<,>))
                    {
                        var valueType = propType.GetGenericArguments()[1];
                        var getValue = typeof(Accessor<TFact>)
                            .GetMethods(BindingFlags.Public | BindingFlags.Instance)
                            .Single(static m => m.Name == nameof(Accessor<TFact>.GetValue) && m.GetParameters().Length == 1)
                            .MakeGenericMethod(valueType);
                        return Expression.Call(accessorParam, getValue, node.Arguments[1]);
                    }
                    if (def == typeof(OptionalPropertyId<,>))
                    {
                        var valueType = propType.GetGenericArguments()[1];
                        var methodName = "ReadOptionalClassProperty";
                        if (valueType.IsValueType)
                        {
                            methodName = "ReadOptionalStructProperty";
                        }
                        var readOpt = typeof(Accessor<TFact>)
                            .GetMethod(name: methodName, bindingAttr: BindingFlags.Instance | BindingFlags.NonPublic)!
                            .MakeGenericMethod(valueType);
                        return Expression.Call(accessorParam, readOpt, node.Arguments[1]);
                    }
                }
            }
            return base.VisitMethodCall(node);
        }

        protected override Expression VisitParameter(ParameterExpression node)
        {
            if (node == factParam)
            {
                UsesFactValue = true;
                UsesOnlyKey = false;
                return FactVariable;
            }
            return base.VisitParameter(node);
        }
    }
}

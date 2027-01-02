using System.Globalization;
using System.Linq.Expressions;
using System.Reflection;
using FactsLib.Native;

namespace FactsLib;

internal static class LambdaFilterCompiler
{
    internal static CompiledFilter Compile(KindSchema kind, LambdaExpression condition) =>
        Compile(kind, condition.Body, condition.Parameters[0]);

    /// <param name="kind">The kind of the facts.</param>
    /// <param name="condition">The condition, which uses <paramref name="fact" />.</param>
    /// <param name="fact">The fact to check.</param>
    internal static CompiledFilter Compile(KindSchema kind, Expression condition, ParameterExpression fact)
    {
        var conjuncts = new List<Expression>();
        CollectAndConjuncts(condition, conjuncts);

        FilterNode? engine = null;
        Expression? rest = null;
        foreach (var conjunct in conjuncts)
        {
            if (TryBuildPushable(conjunct, fact, kind, out var node))
            {
                engine = FilterNode.And(left: engine, right: node);
            }
            else if (rest is null)
            {
                rest = conjunct;
            }
            else
            {
                rest = Expression.AndAlso(left: rest, right: conjunct);
            }
        }
        var library = rest is null ? null : NewLibraryFilter(kind, rest, fact);
        return new CompiledFilter(engine, library);
    }

    private static LibraryFilter NewLibraryFilter(KindSchema kind, Expression condition, ParameterExpression fact)
    {
        var compile = typeof(LambdaFilterCompiler)
            .GetMethod(nameof(CompileForLibrary), BindingFlags.Static | BindingFlags.NonPublic)!
            .MakeGenericMethod(fact.Type)
            .CreateDelegate<Func<KindSchema, Expression, ParameterExpression, LibraryFilter>>();
        return compile(kind, condition, fact);
    }

    private static LibraryFilter CompileForLibrary<TFact>(
        KindSchema kind,
        Expression condition,
        ParameterExpression fact) where TFact : notnull
    {
        var accessorParam = Expression.Parameter(typeof(Accessor<TFact>), name: "accessor");
        var rewriter = new AccessorRewriter<TFact>(factParam: fact, accessorParam: accessorParam, kind);
        var rewritten = rewriter.Visit(condition)!;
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
        var matches = lambda.Compile();
        return new LibraryFilter(row => matches(row.ToFact<TFact>()), rewriter.UsesOnlyKey);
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
        if (property.ClrType.IsEnum && Enum.GetUnderlyingType(property.ClrType) == value.GetType())
        {
            value = Enum.ToObject(property.ClrType, value);
        }

        if (PropertyCodec.Find(value.GetType()) is { } codec)
        {
            converted = codec.ToFactValueBoxed(value);
            return true;
        }

        return false;
    }

    /// <summary>Finds the arguments of a call to <c>Facts.GetValue</c>, or of one whose file hash is read.</summary>
    /// <param name="expr">What may be such a call.</param>
    /// <param name="receiver">The fact that it reads.</param>
    /// <param name="id">The property.</param>
    /// <param name="isFileHash">Whether it reads the hash of the file.</param>
    internal static bool TryReadExtraProperty(
        Expression expr,
        out Expression receiver,
        out Expression id,
        out bool isFileHash)
    {
        var unwrapped = UnwrapConvert(expr, comparingToNull: false);
        isFileHash = false;
        if (unwrapped is MemberExpression { Member.Name: nameof(FactFile.Hash) } hash
            && hash.Member.DeclaringType == typeof(FactFile))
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
            var declaringType = member.Member.DeclaringType!;
            var isNullableValue = member.Member.Name == nameof(Nullable<int>.Value)
                && Nullable.GetUnderlyingType(declaringType) is not null;
            if (!isNullableValue || !skipNullableValue)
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

        if (TryReadExtraProperty(expr: unwrapped, receiver: out var receiver, id: out var id, out isFileHash)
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
        return expr is ConstantExpression { Value: null };
    }

    private static Expression? UnwrapConvert(Expression? expr, bool comparingToNull)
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
        if (fromCore.IsEnum)
        {
            var enumUnderlying = Enum.GetUnderlyingType(fromCore);
            if (enumUnderlying == toCore)
            {
                return true;
            }
            if (IsWideningIntegerConversion(from: enumUnderlying, to: toCore))
            {
                return true;
            }
            return false;
        }
        if (toCore.IsEnum && Enum.GetUnderlyingType(toCore) == fromCore)
        {
            return true;
        }
        if (IsWideningIntegerConversion(from: fromCore, to: toCore))
        {
            return true;
        }
        return false;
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
            if (convert.Method is null)
            {
                if (inner is null)
                {
                    if (!convert.Type.IsValueType || Nullable.GetUnderlyingType(convert.Type) is not null)
                    {
                        return null;
                    }
                    var convertedNull = EvaluateCompiled(expr);
                    return convertedNull;
                }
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
            var memberValue = EvaluateMember(member);
            return memberValue;
        }
        var evaluated = EvaluateCompiled(expr);
        return evaluated;
    }

    /// <summary>Reads a member without compiling, which takes 100 times as long.</summary>
    private static object? EvaluateMember(MemberExpression member)
    {
        object? target = null;
        if (member.Expression is { } owner)
        {
            target = Evaluate(owner);
            // Reflection fails in another way than C# if there is no object, and has no value for a nullable struct.
            if (target is null || Nullable.GetUnderlyingType(owner.Type) is not null)
            {
                var compiledValue = EvaluateCompiled(member);
                return compiledValue;
            }
        }

        if (member.Member is FieldInfo field)
        {
            var fieldValue = field.GetValue(target);
            return fieldValue;
        }
        var property = (PropertyInfo) member.Member;
        var propertyValue = property.GetValue(
            target,
            BindingFlags.DoNotWrapExceptions,
            binder: null,
            index: null,
            culture: null);
        return propertyValue;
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
            if (node is { Expression: ConstantExpression variables, Member: FieldInfo variable })
            {
                // The engine gets the values that variables have now, so this part must use the same.
                return Expression.Constant(variable.GetValue(variables.Value), node.Type);
            }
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
                    // A variable with the id can change later too.
                    var idValue = Evaluate(node.Arguments[1]);
                    var id = Expression.Constant(idValue, propType);
                    var def = propType.GetGenericTypeDefinition();
                    if (def == typeof(PropertyId<,>))
                    {
                        var valueType = propType.GetGenericArguments()[1];
                        var getValue = typeof(Accessor<TFact>)
                            .GetMethods(BindingFlags.Public | BindingFlags.Instance)
                            .Single(static m => m.Name == nameof(Accessor<TFact>.GetValue) && m.GetParameters().Length == 1)
                            .MakeGenericMethod(valueType);
                        return Expression.Call(accessorParam, getValue, id);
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
                        return Expression.Call(accessorParam, readOpt, id);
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

using System.ComponentModel;
using System.Globalization;
using System.Linq.Expressions;
using System.Reflection;
using System.Runtime.CompilerServices;
using FactsLib.Native;

namespace FactsLib;

/// <summary>A filter built from property ids of an untyped fact kind.</summary>
public readonly struct Filter
{
    internal readonly FilterNode? Node;
    internal readonly KindSchema? Owner;

    internal Filter(KindSchema owner, FilterNode node)
    {
        Owner = owner;
        Node = node;
    }

    internal static Filter Missing(PropertySchema? property)
    {
        var required = PropertySchema.Require(property);
        return new Filter(required.Kind, new MissingFilterNode(required));
    }

    internal static Filter EqualTo(PropertySchema? property, FactValue value)
    {
        var required = PropertySchema.Require(property);
        return new Filter(required.Kind, new EqualsFilterNode(required, value));
    }

    internal static Filter EqualToValue<T>(PropertySchema? property, T value)
    {
        ArgumentNullException.ThrowIfNull(value);
        var copy = PropertyCodec.ToFactValue(value);
        return EqualTo(property, copy);
    }

    /// <summary>Fails if the filter cannot be used on facts of <paramref name="kind" />.</summary>
    internal FilterNode RequireFor(KindSchema kind)
    {
        if (Owner is null || Node is null)
        {
            throw new ArgumentException(message: "Filter is not initialized.", paramName: "filter");
        }
        if (!ReferenceEquals(objA: Owner, objB: kind))
        {
            throw new ArgumentException(message: "Filter belongs to a different fact kind.", paramName: "filter");
        }
        return Node;
    }

    /// <summary>Combines two filters with logical AND.</summary>
    public static Filter operator &(Filter left, Filter right) =>
        Combine(left: left, right: right, isAnd: true);

    /// <summary>Combines two filters with logical OR.</summary>
    public static Filter operator |(Filter left, Filter right) =>
        Combine(left: left, right: right, isAnd: false);

    private static Filter Combine(Filter left, Filter right, bool isAnd)
    {
        if (left.Owner is null || left.Node is null)
        {
            throw new ArgumentException("Filter is not initialized.");
        }
        if (right.Owner is null || right.Node is null)
        {
            throw new ArgumentException("Filter is not initialized.");
        }
        if (!ReferenceEquals(objA: left.Owner, objB: right.Owner))
        {
            throw new ArgumentException("Cannot combine filters for different fact kinds.");
        }
        var combined = new BinaryFilterNode(left: left.Node, right: right.Node, isAnd: isAnd);
        return new Filter(left.Owner, combined);
    }
}

/// <summary>A filter built from property ids of a fact kind bound to <typeparamref name="TFact" />.</summary>
public readonly struct Filter<TFact> where TFact : notnull
{
    private readonly Filter _filter;

    internal Filter(Filter filter)
    {
        _filter = filter;
    }

    internal FilterNode RequireFor(KindSchema kind) => _filter.RequireFor(kind);

    /// <summary>Combines two filters with logical AND.</summary>
    public static Filter<TFact> operator &(Filter<TFact> left, Filter<TFact> right) =>
        new(left._filter & right._filter);

    /// <summary>Combines two filters with logical OR.</summary>
    public static Filter<TFact> operator |(Filter<TFact> left, Filter<TFact> right) =>
        new(left._filter | right._filter);
}

/// <summary>Extension methods for building property filters.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class Filters
{
    extension<T>(PropertyId<T> property) where T : notnull
    {
        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter EqualTo(T value) =>
            Filter.EqualToValue(property.Property, value);

        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter EqualTo(Accessor<T> value) =>
            Filter.EqualTo(property.Property, value.ToFactValue());
    }

    extension<T>(OptionalPropertyId<T> property) where T : notnull
    {
        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter EqualTo(T value) =>
            Filter.EqualToValue(property.Property, value);

        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter EqualTo(Accessor<T> value) =>
            Filter.EqualTo(property.Property, value.ToFactValue());
    }

    extension(PropertyId<string> property)
    {
        /// <summary>Matches facts where this text property equals <paramref name="value" />.</summary>
        public Filter EqualTo(ReadOnlySpan<char> value) =>
            Filter.EqualTo(property.Property, FactValue.FromText(value));

        /// <summary>Matches facts where this text property equals <paramref name="utf8" />.</summary>
        public Filter EqualTo(ReadOnlySpan<byte> utf8) =>
            Filter.EqualTo(property.Property, FactValue.FromBytes(utf8));
    }

    extension(OptionalPropertyId<string> property)
    {
        /// <summary>Matches facts where this text property equals <paramref name="value" />.</summary>
        public Filter EqualTo(ReadOnlySpan<char> value) =>
            Filter.EqualTo(property.Property, FactValue.FromText(value));

        /// <summary>Matches facts where this text property equals <paramref name="utf8" />.</summary>
        public Filter EqualTo(ReadOnlySpan<byte> utf8) =>
            Filter.EqualTo(property.Property, FactValue.FromBytes(utf8));
    }

    extension(PropertyId<byte[]> property)
    {
        /// <summary>Matches facts where this bytes property equals <paramref name="value" />.</summary>
        public Filter EqualTo(ReadOnlySpan<byte> value) =>
            Filter.EqualTo(property.Property, FactValue.FromBytes(value));
    }

    extension(OptionalPropertyId<byte[]> property)
    {
        /// <summary>Matches facts where this bytes property equals <paramref name="value" />.</summary>
        public Filter EqualTo(ReadOnlySpan<byte> value) =>
            Filter.EqualTo(property.Property, FactValue.FromBytes(value));
    }

    extension<TFact, T>(PropertyId<TFact, T> property) where TFact : notnull where T : notnull
    {
        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(T value) =>
            new(Filter.EqualToValue(property.Property, value));

        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(Accessor<T> value)
        {
            var filter = Filter.EqualTo(property.Property, value.ToFactValue());
            return new Filter<TFact>(filter);
        }
    }

    extension<TFact, T>(OptionalPropertyId<TFact, T> property) where TFact : notnull where T : notnull
    {
        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(T value) =>
            new(Filter.EqualToValue(property.Property, value));

        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(Accessor<T> value)
        {
            var filter = Filter.EqualTo(property.Property, value.ToFactValue());
            return new Filter<TFact>(filter);
        }
    }

    extension<TFact>(PropertyId<TFact, string> property) where TFact : notnull
    {
        /// <summary>Matches facts where this text property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<char> value) =>
            new(Filter.EqualTo(property.Property, FactValue.FromText(value)));

        /// <summary>Matches facts where this text property equals <paramref name="utf8" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> utf8) =>
            new(Filter.EqualTo(property.Property, FactValue.FromBytes(utf8)));
    }

    extension<TFact>(OptionalPropertyId<TFact, string> property) where TFact : notnull
    {
        /// <summary>Matches facts where this text property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<char> value) =>
            new(Filter.EqualTo(property.Property, FactValue.FromText(value)));

        /// <summary>Matches facts where this text property equals <paramref name="utf8" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> utf8) =>
            new(Filter.EqualTo(property.Property, FactValue.FromBytes(utf8)));
    }

    extension<TFact>(PropertyId<TFact, byte[]> property) where TFact : notnull
    {
        /// <summary>Matches facts where this bytes property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> value) =>
            new(Filter.EqualTo(property.Property, FactValue.FromBytes(value)));
    }

    extension<TFact>(OptionalPropertyId<TFact, byte[]> property) where TFact : notnull
    {
        /// <summary>Matches facts where this bytes property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> value) =>
            new(Filter.EqualTo(property.Property, FactValue.FromBytes(value)));
    }

    extension<TFact>(PropertyId<TFact, FileContent> property) where TFact : notnull
    {
        /// <summary>Matches facts where this file property has the given hash.</summary>
        public Filter<TFact> EqualTo(Hash<byte[]> hash) =>
            new(Filter.EqualToValue(property.Property, hash));

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter<TFact> EqualTo(FileContent file) => throw null!;

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter<TFact> EqualTo(Accessor<FileContent> file) => throw null!;
    }

    extension<TFact>(OptionalPropertyId<TFact, FileContent> property) where TFact : notnull
    {
        /// <summary>Matches facts where this file property has the given hash.</summary>
        public Filter<TFact> EqualTo(Hash<byte[]> hash) =>
            new(Filter.EqualToValue(property.Property, hash));

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter<TFact> EqualTo(FileContent file) => throw null!;

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter<TFact> EqualTo(Accessor<FileContent> file) => throw null!;
    }

    extension(PropertyId<FileContent> property)
    {
        /// <summary>Matches facts where this file property has the given hash.</summary>
        public Filter EqualTo(Hash<byte[]> hash) =>
            Filter.EqualToValue(property.Property, hash);

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter EqualTo(FileContent file) => throw null!;

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter EqualTo(Accessor<FileContent> file) => throw null!;
    }

    extension(OptionalPropertyId<FileContent> property)
    {
        /// <summary>Matches facts where this file property has the given hash.</summary>
        public Filter EqualTo(Hash<byte[]> hash) =>
            Filter.EqualToValue(property.Property, hash);

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter EqualTo(FileContent file) => throw null!;

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter EqualTo(Accessor<FileContent> file) => throw null!;
    }
}

internal abstract class FilterNode;

internal sealed class MissingFilterNode(PropertySchema property) : FilterNode
{
    internal PropertySchema Property { get; } = property;
}

internal sealed class EqualsFilterNode(PropertySchema property, FactValue value) : FilterNode
{
    internal PropertySchema Property { get; } = property;
    internal FactValue Value { get; } = value;
}

internal sealed class BinaryFilterNode(FilterNode left, FilterNode right, bool isAnd) : FilterNode
{
    internal FilterNode Left { get; } = left;
    internal FilterNode Right { get; } = right;
    internal bool IsAnd { get; } = isAnd;
}

internal readonly record struct CompiledLambdaFilter<TFact>(
    FilterNode? Pushable,
    Func<Accessor<TFact>, bool>? Residual) where TFact : notnull;

internal static class FilterCompiler
{
    internal static unsafe nint Compile(EngineHandle engine, KindSchema kind, FilterNode node)
    {
        NativeCall.ThrowIfError(
            NativeMethods.FilterCreate(engine, kind.NativeId, out var filter, out var error),
            in error);
        try
        {
            EmitNode(filter, node);
            return filter;
        }
        catch
        {
            NativeMethods.FilterFree(filter);
            throw;
        }
    }

    private static void EmitNode(nint filter, FilterNode node)
    {
        // The engine refuses a filter this deep, but overflowing the stack would end the process first.
        RuntimeHelpers.EnsureSufficientExecutionStack();
        switch (node)
        {
            case MissingFilterNode missing:
                var missingCode = NativeMethods.FilterMissing(filter, missing.Property.NativeId, out var missingError);
                NativeCall.ThrowIfError(missingCode, in missingError);
                return;
            case EqualsFilterNode eq:
                eq.Value.WriteTo(PropertySink.ForFilter(filter, eq.Property.NativeId));
                return;
            case BinaryFilterNode binary:
                EmitNode(filter, binary.Left);
                EmitNode(filter, binary.Right);
                var combineCode = binary.IsAnd
                    ? NativeMethods.FilterAnd(filter, out var combineError)
                    : NativeMethods.FilterOr(filter, out combineError);
                NativeCall.ThrowIfError(combineCode, in combineError);
                return;
            default:
                var message = $"Unknown filter node type: {node.GetType().Name}.";
                throw new ArgumentException(message);
        }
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
            return new CompiledLambdaFilter<TFact>(pushable, Residual: null);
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
        return new CompiledLambdaFilter<TFact>(pushable, compiled);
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

        if (expr is BinaryExpression { NodeType: ExpressionType.Equal } eq)
        {
            if (TryMatchComparison(propertySide: eq.Left, valueSide: eq.Right, param, kind, out node))
            {
                return true;
            }
            if (TryMatchComparison(propertySide: eq.Right, valueSide: eq.Left, param, kind, out node))
            {
                return true;
            }
        }

        return false;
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

        if (isFileHash)
        {
            if (value is Hash<byte[]> fileHash)
            {
                var hashValue = FactValue.FromHash(fileHash.ToNative());
                node = new EqualsFilterNode(property, hashValue);
                return true;
            }
            return false;
        }

        if (property.Descriptor.Type == FactsType.File || value is byte[])
        {
            return false;
        }

        if (PropertyCodec.Find(value.GetType()) is { } codec)
        {
            node = new EqualsFilterNode(property, codec.ToFactValueBoxed(value));
            return true;
        }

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

        if (unwrapped is MethodCallExpression call && IsFactsGetValueMethod(call))
        {
            var arg0 = UnwrapConvert(call.Arguments[0], comparingToNull: false);
            if (arg0 == param
                && !ContainsParameter(call.Arguments[1], param)
                && TryExtractPropertyId(call.Arguments[1], kind, out property))
            {
                return true;
            }
        }

        var parts = new List<string>();
        Expression? current = unwrapped;
        while (current is MemberExpression member)
        {
            parts.Add(member.Member.Name);
            current = UnwrapConvert(member.Expression, comparingToNull: false);
        }
        if (current != param || parts.Count == 0)
        {
            return false;
        }

        parts.Reverse();
        var fullName = string.Join(separator: '.', values: parts);
        if (kind.TryGetProperty(fullName, out property) && property.IsClrMapped)
        {
            return true;
        }

        var fileNameParts = parts.Take(parts.Count - 1);
        if (parts.Count >= 2)
        {
            if (parts[^1] == "Hash")
            {
                var fileName = string.Join(separator: '.', values: fileNameParts);
                if (kind.TryGetProperty(fileName, out property)
                    && property.IsClrMapped
                    && property.Descriptor.Type == FactsType.File)
                {
                    isFileHash = true;
                    return true;
                }
            }
        }

        return false;
    }

    private static bool TryExtractPropertyId(Expression expr, KindSchema kind, out PropertySchema property)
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

    private static bool ContainsParameter(Expression expr, ParameterExpression param)
    {
        var finder = new ParameterFinder(param);
        finder.Visit(expr);
        return finder.Found;
    }

    private static object? Evaluate(Expression expr)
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

        protected override Expression VisitMethodCall(MethodCallExpression node)
        {
            if (IsFactsGetValueMethod(node))
            {
                var receiver = UnwrapConvert(node.Arguments[0], comparingToNull: false);
                var isMatch = receiver == factParam && !ContainsParameter(node.Arguments[1], factParam);
                if (isMatch && TryExtractPropertyId(node.Arguments[1], kind, out _))
                {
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
                return FactVariable;
            }
            return base.VisitParameter(node);
        }
    }
}

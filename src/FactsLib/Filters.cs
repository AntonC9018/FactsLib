using System.ComponentModel;
using System.Globalization;
using System.Linq.Expressions;
using System.Reflection;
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

    internal static Filter Missing(KindSchema owner, PropertySchema property) =>
        new(owner, new MissingFilterNode(property));

    internal static Filter Equals(KindSchema owner, PropertySchema property, FactValue value) =>
        new(owner, new EqualsFilterNode(property, value));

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
    internal readonly FilterNode? Node;
    internal readonly KindSchema? Owner;

    internal Filter(KindSchema owner, FilterNode node)
    {
        Owner = owner;
        Node = node;
    }

    internal static Filter<TFact> Missing(KindSchema owner, PropertySchema property) =>
        new(owner, new MissingFilterNode(property));

    internal static Filter<TFact> Equals(KindSchema owner, PropertySchema property, FactValue value) =>
        new(owner, new EqualsFilterNode(property, value));

    /// <summary>Combines two filters with logical AND.</summary>
    public static Filter<TFact> operator &(Filter<TFact> left, Filter<TFact> right) =>
        Combine(left: left, right: right, isAnd: true);

    /// <summary>Combines two filters with logical OR.</summary>
    public static Filter<TFact> operator |(Filter<TFact> left, Filter<TFact> right) =>
        Combine(left: left, right: right, isAnd: false);

    private static Filter<TFact> Combine(Filter<TFact> left, Filter<TFact> right, bool isAnd)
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
        return new Filter<TFact>(left.Owner, combined);
    }
}

/// <summary>Extension methods for building property filters.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class Filters
{
    extension<T>(PropertyId<T> property) where T : notnull
    {
        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter EqualTo(T value)
        {
            ArgumentNullException.ThrowIfNull(value);
            var owner = RequireOwner(property.Owner, property.Property);
            var boxed = PropertyCodec.BoxValue(value);
            return Filter.Equals(owner, property.Property!, boxed);
        }

        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter EqualTo(Accessor<T> value)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var boxed = PropertyCodec.BoxAccessor(value);
            return Filter.Equals(owner, property.Property!, boxed);
        }
    }

    extension<T>(OptionalPropertyId<T> property) where T : notnull
    {
        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter EqualTo(T value)
        {
            ArgumentNullException.ThrowIfNull(value);
            var owner = RequireOwner(property.Owner, property.Property);
            var boxed = PropertyCodec.BoxValue(value);
            return Filter.Equals(owner, property.Property!, boxed);
        }

        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter EqualTo(Accessor<T> value)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var boxed = PropertyCodec.BoxAccessor(value);
            return Filter.Equals(owner, property.Property!, boxed);
        }
    }

    extension(PropertyId<string> property)
    {
        /// <summary>Matches facts where this text property equals <paramref name="value" />.</summary>
        public Filter EqualTo(ReadOnlySpan<char> value)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromText(value);
            return Filter.Equals(owner, property.Property!, factValue);
        }

        /// <summary>Matches facts where this text property equals <paramref name="utf8" />.</summary>
        public Filter EqualTo(ReadOnlySpan<byte> utf8)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromTextBytes(utf8.ToArray());
            return Filter.Equals(owner, property.Property!, factValue);
        }
    }

    extension(OptionalPropertyId<string> property)
    {
        /// <summary>Matches facts where this text property equals <paramref name="value" />.</summary>
        public Filter EqualTo(ReadOnlySpan<char> value)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromText(value);
            return Filter.Equals(owner, property.Property!, factValue);
        }

        /// <summary>Matches facts where this text property equals <paramref name="utf8" />.</summary>
        public Filter EqualTo(ReadOnlySpan<byte> utf8)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromTextBytes(utf8.ToArray());
            return Filter.Equals(owner, property.Property!, factValue);
        }
    }

    extension(PropertyId<byte[]> property)
    {
        /// <summary>Matches facts where this bytes property equals <paramref name="value" />.</summary>
        public Filter EqualTo(ReadOnlySpan<byte> value)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromBytes(value);
            return Filter.Equals(owner, property.Property!, factValue);
        }
    }

    extension(OptionalPropertyId<byte[]> property)
    {
        /// <summary>Matches facts where this bytes property equals <paramref name="value" />.</summary>
        public Filter EqualTo(ReadOnlySpan<byte> value)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromBytes(value);
            return Filter.Equals(owner, property.Property!, factValue);
        }
    }

    extension<TFact, T>(PropertyId<TFact, T> property) where TFact : notnull where T : notnull
    {
        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(T value)
        {
            ArgumentNullException.ThrowIfNull(value);
            var owner = RequireOwner(property.Owner, property.Property);
            var boxed = PropertyCodec.BoxValue(value);
            return Filter<TFact>.Equals(owner, property.Property!, boxed);
        }

        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(Accessor<T> value)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var boxed = PropertyCodec.BoxAccessor(value);
            return Filter<TFact>.Equals(owner, property.Property!, boxed);
        }
    }

    extension<TFact, T>(OptionalPropertyId<TFact, T> property) where TFact : notnull where T : notnull
    {
        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(T value)
        {
            ArgumentNullException.ThrowIfNull(value);
            var owner = RequireOwner(property.Owner, property.Property);
            var boxed = PropertyCodec.BoxValue(value);
            return Filter<TFact>.Equals(owner, property.Property!, boxed);
        }

        /// <summary>Matches facts where this property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(Accessor<T> value)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var boxed = PropertyCodec.BoxAccessor(value);
            return Filter<TFact>.Equals(owner, property.Property!, boxed);
        }
    }

    extension<TFact>(PropertyId<TFact, string> property) where TFact : notnull
    {
        /// <summary>Matches facts where this text property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<char> value)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromText(value);
            return Filter<TFact>.Equals(owner, property.Property!, factValue);
        }

        /// <summary>Matches facts where this text property equals <paramref name="utf8" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> utf8)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromTextBytes(utf8.ToArray());
            return Filter<TFact>.Equals(owner, property.Property!, factValue);
        }
    }

    extension<TFact>(OptionalPropertyId<TFact, string> property) where TFact : notnull
    {
        /// <summary>Matches facts where this text property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<char> value)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromText(value);
            return Filter<TFact>.Equals(owner, property.Property!, factValue);
        }

        /// <summary>Matches facts where this text property equals <paramref name="utf8" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> utf8)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromTextBytes(utf8.ToArray());
            return Filter<TFact>.Equals(owner, property.Property!, factValue);
        }
    }

    extension<TFact>(PropertyId<TFact, byte[]> property) where TFact : notnull
    {
        /// <summary>Matches facts where this bytes property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> value)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromBytes(value);
            return Filter<TFact>.Equals(owner, property.Property!, factValue);
        }
    }

    extension<TFact>(OptionalPropertyId<TFact, byte[]> property) where TFact : notnull
    {
        /// <summary>Matches facts where this bytes property equals <paramref name="value" />.</summary>
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> value)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromBytes(value);
            return Filter<TFact>.Equals(owner, property.Property!, factValue);
        }
    }

    extension<TFact>(PropertyId<TFact, FileContent> property) where TFact : notnull
    {
        /// <summary>Matches facts where this file property has the given hash.</summary>
        public Filter<TFact> EqualTo(Hash<byte[]> hash)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromHash(hash.ToNative());
            return Filter<TFact>.Equals(owner, property.Property!, factValue);
        }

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
        public Filter<TFact> EqualTo(Hash<byte[]> hash)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromHash(hash.ToNative());
            return Filter<TFact>.Equals(owner, property.Property!, factValue);
        }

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
        public Filter EqualTo(Hash<byte[]> hash)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromHash(hash.ToNative());
            return Filter.Equals(owner, property.Property!, factValue);
        }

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
        public Filter EqualTo(Hash<byte[]> hash)
        {
            var owner = RequireOwner(property.Owner, property.Property);
            var factValue = FactValue.FromHash(hash.ToNative());
            return Filter.Equals(owner, property.Property!, factValue);
        }

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter EqualTo(FileContent file) => throw null!;

        /// <summary>Files are compared by hash.</summary>
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter EqualTo(Accessor<FileContent> file) => throw null!;
    }

    private static KindSchema RequireOwner(KindSchema? owner, PropertySchema? property)
    {
        if (owner is null || property is null)
        {
            throw new ArgumentException("PropertyId is not initialized.");
        }
        return owner;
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
    internal static unsafe nint Compile(NativeEngine engine, KindSchema kind, FilterNode node)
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
        switch (node)
        {
            case MissingFilterNode missing:
                var missingCode = NativeMethods.FilterMissing(filter, missing.Property.NativeId);
                NativeCall.ThrowIfErrorCode(missingCode);
                return;
            case EqualsFilterNode eq:
                EmitEquals(filter, eq.Property, eq.Value);
                return;
            case BinaryFilterNode binary:
                EmitNode(filter, binary.Left);
                EmitNode(filter, binary.Right);
                var combineCode = binary.IsAnd
                    ? NativeMethods.FilterAnd(filter)
                    : NativeMethods.FilterOr(filter);
                NativeCall.ThrowIfErrorCode(combineCode);
                return;
            default:
                var message = $"Unknown filter node type: {node.GetType().Name}.";
                throw new ArgumentException(message);
        }
    }

    private static unsafe void EmitEquals(nint filter, PropertySchema property, in FactValue value)
    {
        switch (value.Kind)
        {
            case FactValueKind.Integer:
                NativeCall.ThrowIfErrorCode(NativeMethods.FilterInteger(filter, property.NativeId, value.IntValue));
                return;
            case FactValueKind.Timestamp:
                var timestamp = new NativeTimestamp(value.IntValue);
                NativeCall.ThrowIfErrorCode(NativeMethods.FilterTimestamp(filter, property.NativeId, timestamp));
                return;
            case FactValueKind.Text:
            case FactValueKind.Bytes:
                fixed (byte* ptr = value.Bytes)
                {
                    var text = NativeText.FromBytes(ptr, value.Bytes.Length);
                    NativeCall.ThrowIfErrorCode(NativeMethods.FilterText(filter, property.NativeId, text));
                }
                return;
            case FactValueKind.Hash:
                var hash = value.HashValue;
                var hashCode = NativeMethods.FilterHash(filter, property.NativeId, in hash);
                NativeCall.ThrowIfErrorCode(hashCode);
                return;
            case FactValueKind.Fingerprint:
                fixed (byte* ptr = value.Bytes)
                {
                    var fpText = NativeText.FromBytes(ptr, value.Bytes.Length);
                    NativeCall.ThrowIfErrorCode(NativeMethods.FilterFingerprint(filter, property.NativeId, fpText));
                }
                return;
            default:
                var message = $"Unsupported filter value kind: {value.Kind}.";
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

        if (expr is BinaryExpression { NodeType: ExpressionType.AndAlso } and)
        {
            if (TryBuildPushable(and.Left, param, kind, out var left)
                && TryBuildPushable(and.Right, param, kind, out var right))
            {
                node = new BinaryFilterNode(left: left, right: right, isAnd: true);
                return true;
            }
            return false;
        }

        if (expr is BinaryExpression { NodeType: ExpressionType.OrElse } or)
        {
            if (TryBuildPushable(or.Left, param, kind, out var left)
                && TryBuildPushable(or.Right, param, kind, out var right))
            {
                node = new BinaryFilterNode(left: left, right: right, isAnd: false);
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

        if (PropertyCodec.IsSupportedLeafType(value.GetType()))
        {
            node = new EqualsFilterNode(property, PropertyCodec.BoxValueObject(value));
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

        if (unwrapped is MethodCallExpression call && call.Method.Name == "GetValue")
        {
            if (call.Arguments.Count == 2)
            {
                var arg0 = UnwrapConvert(call.Arguments[0], comparingToNull: false);
                if (arg0 == param && TryExtractPropertyId(call.Arguments[1], kind, out property))
                {
                    return true;
                }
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
        if (kind.TryGetProperty(fullName, out property))
        {
            return true;
        }

        var fileNameParts = parts.Take(parts.Count - 1);
        if (parts.Count >= 2)
        {
            if (parts[^1] == "Hash")
            {
                var fileName = string.Join(separator: '.', values: fileNameParts);
                if (kind.TryGetProperty(fileName, out property))
                {
                    if (property.Descriptor.Type == FactsType.File)
                    {
                        isFileHash = true;
                        return true;
                    }
                }
            }
        }

        return false;
    }

    private static bool TryExtractPropertyId(Expression expr, KindSchema kind, out PropertySchema property)
    {
        property = null!;
        var value = Evaluate(expr);
        if (value is null)
        {
            return false;
        }

        var type = value.GetType();
        if (!type.IsGenericType)
        {
            return false;
        }
        var def = type.GetGenericTypeDefinition();
        if (def != typeof(PropertyId<,>) && def != typeof(OptionalPropertyId<,>))
        {
            return false;
        }

        var ownerField = type.GetField(name: "Owner", bindingAttr: BindingFlags.Instance | BindingFlags.NonPublic);
        var propField = type.GetField(name: "Property", bindingAttr: BindingFlags.Instance | BindingFlags.NonPublic);
        if (ownerField?.GetValue(value) is KindSchema owner && propField?.GetValue(value) is PropertySchema prop)
        {
            if (ReferenceEquals(objA: owner, objB: kind))
            {
                property = prop;
                return true;
            }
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
                return null;
            }
            if (convert.Method is null)
            {
                var target = Nullable.GetUnderlyingType(convert.Type) ?? convert.Type;
                if (target.IsInstanceOfType(inner))
                {
                    return inner;
                }
                if (target.IsEnum && inner is IConvertible)
                {
                    return Enum.ToObject(target, inner);
                }
                if (inner is IConvertible)
                {
                    return Convert.ChangeType(inner, target, CultureInfo.InvariantCulture);
                }
            }
            var convertLambda = Expression.Lambda(expr)
                .Compile();
            var converted = convertLambda.DynamicInvoke();
            return converted;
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
        var compiled = Expression.Lambda(expr).Compile();
        var evaluated = compiled.DynamicInvoke();
        return evaluated;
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
            if (node.Method.Name == "GetValue"
                && node.Arguments.Count == 2)
            {
                var receiver = UnwrapConvert(node.Arguments[0], comparingToNull: false);
                var isMatch = receiver == factParam;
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

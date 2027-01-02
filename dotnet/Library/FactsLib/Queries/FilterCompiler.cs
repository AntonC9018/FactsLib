using FactsLib.Native;

namespace FactsLib;

internal abstract class FilterNode
{
    /// <summary>Whether the filter can be checked with only the key of a fact.</summary>
    internal abstract bool UsesOnlyKey { get; }

    /// <summary>Joins two filters, of which null accepts every fact.</summary>
    internal static FilterNode? And(FilterNode? left, FilterNode? right)
    {
        if (left is null)
        {
            return right;
        }
        if (right is null)
        {
            return left;
        }
        return new BinaryFilterNode(left: left, right: right, isAnd: true);
    }
}

internal sealed class MissingFilterNode(PropertySchema property) : FilterNode
{
    internal PropertySchema Property { get; } = property;
    internal override bool UsesOnlyKey => Property.IsKey;
}

internal sealed class EqualsFilterNode(PropertySchema property, FactValue value) : FilterNode
{
    internal PropertySchema Property { get; } = property;
    internal FactValue Value { get; } = value;
    internal override bool UsesOnlyKey => Property.IsKey;
}

internal sealed class BinaryFilterNode(FilterNode left, FilterNode right, bool isAnd) : FilterNode
{
    internal FilterNode Left { get; } = left;
    internal FilterNode Right { get; } = right;
    internal bool IsAnd { get; } = isAnd;
    internal override bool UsesOnlyKey { get; } = left.UsesOnlyKey && right.UsesOnlyKey;
}

internal sealed class NotFilterNode(FilterNode negated) : FilterNode
{
    internal FilterNode Negated { get; } = negated;
    internal override bool UsesOnlyKey { get; } = negated.UsesOnlyKey;
}

/// <summary>A filter in the engine, which is freed when this is disposed.</summary>
/// <param name="handle">The filter, or 0 for one that accepts every fact.</param>
internal readonly ref struct NativeFilter(nint handle)
{
    internal nint Handle { get; } = handle;

    public void Dispose()
    {
        if (Handle != 0)
        {
            NativeMethods.FilterFree(Handle);
        }
    }
}

internal static class FilterCompiler
{
    /// <param name="engine">The engine that checks the filter.</param>
    /// <param name="kind">The kind of the facts.</param>
    /// <param name="root">The filter. Null accepts every fact.</param>
    internal static NativeFilter Compile(EngineHandle engine, KindSchema kind, FilterNode? root)
    {
        if (root is null)
        {
            return default;
        }
        NativeCall.ThrowIfError(
            NativeMethods.FilterCreate(engine, kind.NativeId, out var filter, out var error),
            in error);
        try
        {
            foreach (var step in InStackOrder(root))
            {
                Emit(filter, step);
            }
            return new NativeFilter(filter);
        }
        catch
        {
            NativeMethods.FilterFree(filter);
            throw;
        }
    }

    /// <summary>Returns the nodes, each after those that it consists of.</summary>
    /// <remarks>A filter can be nested deeply, so recursion could overflow the stack.</remarks>
    private static Stack<FilterNode> InStackOrder(FilterNode root)
    {
        var ordered = new Stack<FilterNode>();
        var left = new Stack<FilterNode>([root]);
        while (left.TryPop(out var node))
        {
            ordered.Push(node);
            if (node is BinaryFilterNode binary)
            {
                left.Push(binary.Left);
                left.Push(binary.Right);
            }
            else if (node is NotFilterNode not)
            {
                left.Push(not.Negated);
            }
        }
        return ordered;
    }

    /// <summary>Adds a condition, or replaces those that <paramref name="node" /> consists of.</summary>
    private static void Emit(nint filter, FilterNode node)
    {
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
                var combineCode = binary.IsAnd
                    ? NativeMethods.FilterAnd(filter, out var combineError)
                    : NativeMethods.FilterOr(filter, out combineError);
                NativeCall.ThrowIfError(combineCode, in combineError);
                return;
            case NotFilterNode:
                NativeCall.ThrowIfError(NativeMethods.FilterNot(filter, out var notError), in notError);
                return;
            default:
                var message = $"Unknown filter node type: {node.GetType().Name}.";
                throw new ArgumentException(message);
        }
    }
}

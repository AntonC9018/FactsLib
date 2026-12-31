using FactsLib.Generated;
using FactsLib.Native;

namespace FactsLib;

internal abstract class FilterNode
{
    /// <summary>Whether the filter can be checked with only the key of a fact.</summary>
    internal abstract bool UsesOnlyKey { get; }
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

/// <summary>A filter that writes itself, so nothing has to be built from its conditions first.</summary>
internal abstract class GeneratedFilterNode : FilterNode
{
    internal abstract void Write(FilterWriter target);
}

internal sealed class GeneratedFilterNode<TValues>(TValues values, FilterShape<TValues> shape) : GeneratedFilterNode
{
    internal override bool UsesOnlyKey => shape.UsesOnlyKey;
    internal override void Write(FilterWriter target) => shape.Write(values, target);
}

internal static class FilterCompiler
{
    internal static unsafe nint Compile(EngineHandle engine, KindSchema kind, FilterNode node)
    {
        NativeCall.ThrowIfError(
            NativeMethods.FilterCreate(engine, kind.NativeId, out var filter, out var error),
            in error);
        try
        {
            foreach (var step in InStackOrder(node))
            {
                Emit(filter, kind, step);
            }
            return filter;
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
    private static void Emit(nint filter, KindSchema kind, FilterNode node)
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
            case GeneratedFilterNode generated:
                generated.Write(new FilterWriter(filter, kind));
                return;
            default:
                var message = $"Unknown filter node type: {node.GetType().Name}.";
                throw new ArgumentException(message);
        }
    }
}

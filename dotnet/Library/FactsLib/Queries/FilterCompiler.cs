using System.Runtime.CompilerServices;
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
            case NotFilterNode not:
                EmitNode(filter, not.Negated);
                NativeCall.ThrowIfError(NativeMethods.FilterNot(filter, out var notError), in notError);
                return;
            default:
                var message = $"Unknown filter node type: {node.GetType().Name}.";
                throw new ArgumentException(message);
        }
    }
}

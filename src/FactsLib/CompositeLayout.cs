using System.Collections.Concurrent;

namespace FactsLib;

/// <summary>How facts and nested objects are laid out as a run of leaf properties.</summary>
internal static class CompositeLayout
{
    private static readonly ConcurrentDictionary<Type, int> LeafCounts = new();

    /// <summary>The number of properties of a leaf or nested type.</summary>
    internal static int CountLeavesOf<T>() =>
        PropertyCodec<T>.Instance is null ? GetLeafCount(typeof(T)) : 1;

    /// <summary>The number of properties of a type that is not a leaf itself.</summary>
    internal static int GetLeafCount(Type type) =>
        LeafCounts.GetOrAdd(type, static t => CountLeaves(t, new NestingGuard()));

    internal static bool LeavesEqual(
        RowLocation locA,
        ReadOnlySpan<PropertySchema> leavesA,
        RowLocation locB,
        ReadOnlySpan<PropertySchema> leavesB)
    {
        if (leavesA.Length != leavesB.Length)
        {
            return false;
        }
        var equal = true;
        for (var i = 0; equal && i < leavesA.Length; i++)
        {
            var leafA = leavesA[i];
            var leafB = leavesB[i];
            if (leafA.ClrType != leafB.ClrType)
            {
                return false;
            }
            var cellA = locA.GetCell(leafA.NativeId);
            var cellB = locB.GetCell(leafB.NativeId);
            equal = leafA.Codec.CellsEqual(left: in cellA, right: in cellB);
        }
        GC.KeepAlive(locA.Page);
        GC.KeepAlive(locB.Page);
        return equal;
    }

    internal static void AddLeafHashes(ref HashCode hash, RowLocation loc, ReadOnlySpan<PropertySchema> leaves)
    {
        foreach (var leaf in leaves)
        {
            var cell = loc.GetCell(leaf.NativeId);
            leaf.Codec.AddCellHash(ref hash, in cell);
        }
        GC.KeepAlive(loc.Page);
    }

    private static int CountLeaves(Type type, NestingGuard nesting)
    {
        nesting.Enter(type);
        var layout = ObjectLayout.Of(type);
        var count = 0;
        foreach (var member in layout.Members)
        {
            count += PropertyCodec.Find(member.Type) is null
                ? CountLeaves(Nullable.GetUnderlyingType(member.Type) ?? member.Type, nesting)
                : 1;
        }
        nesting.Leave(type);
        return count;
    }
}

/// <summary>Refuses types that contain themselves or are nested too deeply.</summary>
internal sealed class NestingGuard
{
    private const int MaxNestingDepth = 32;
    private readonly HashSet<Type> _ancestors = [];

    internal void Enter(Type type)
    {
        if (!_ancestors.Add(type))
        {
            var message = $"Type '{type.FullName}' is recursive and cannot be flattened into properties.";
            throw new ArgumentException(message);
        }
        if (_ancestors.Count > MaxNestingDepth + 1)
        {
            var message = $"Type '{type.FullName}' exceeds maximum nesting depth ({MaxNestingDepth}).";
            throw new ArgumentException(message);
        }
    }

    internal void Leave(Type type) => _ancestors.Remove(type);
}

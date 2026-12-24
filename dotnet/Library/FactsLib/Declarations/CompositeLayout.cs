using System.Collections.Concurrent;
using System.Reflection;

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

    /// <summary>
    /// Finds a property that every object of a nested type has, as a path such as "Pdf.Name". Returns null if each of
    /// them may be missing.
    /// </summary>
    internal static string? FindRequiredLeaf(Type type)
    {
        var nullability = new NullabilityInfoContext();
        foreach (var member in ObjectLayout.Of(type).Members)
        {
            if (member.IsNullable(nullability))
            {
                continue;
            }
            var name = member.Member.Name;
            if (PropertyCodec.Find(member.Type) is not null)
            {
                return name;
            }
            if (FindRequiredLeaf(member.Type) is { } nested)
            {
                return $"{name}.{nested}";
            }
        }
        return null;
    }

    internal static bool LeavesEqual(
        RowLocation locA,
        ReadOnlySpan<PropertySchema> leavesA,
        RowLocation locB,
        ReadOnlySpan<PropertySchema> leavesB,
        bool checkNames = false)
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
            if (checkNames && leafA.Name != leafB.Name)
            {
                return false;
            }
            using var cellA = locA.GetCell(leafA.NativeId);
            using var cellB = locB.GetCell(leafB.NativeId);
            equal = leafA.Codec.CellsEqual(left: in cellA, right: in cellB);
        }
        return equal;
    }

    internal static void AddLeafHashes(ref HashCode hash, RowLocation loc, ReadOnlySpan<PropertySchema> leaves)
    {
        foreach (var leaf in leaves)
        {
            using var cell = loc.GetCell(leaf.NativeId);
            leaf.Codec.AddCellHash(ref hash, in cell);
        }
    }

    private static int CountLeaves(Type type, NestingGuard nesting)
    {
        nesting.Enter(type);
        var layout = ObjectLayout.Of(type);
        var count = 0;
        foreach (var member in layout.Members)
        {
            if (PropertyCodec.Find(member.Type) is not null)
            {
                count += 1;
                continue;
            }
            var nested = Nullable.GetUnderlyingType(member.Type) ?? member.Type;
            if (!TypeMemberLayout.IsNestedCompositeCandidate(nested))
            {
                var message = $"Member '{member.Member.Name}' on '{type.FullName}' has unsupported property type '{nested.FullName}'.";
                throw new ArgumentException(message);
            }
            count += CountLeaves(nested, nesting);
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

using System.Collections;

namespace FactsLib;

/// <summary>
/// The default order of a type, except that strings are compared by their characters, also in a tuple. So it does not
/// depend on the culture of the computer.
/// </summary>
internal static class ValueOrder<TValue>
{
    internal static IComparer<TValue> Comparer { get; } = NewComparer();

    private static IComparer<TValue> NewComparer()
    {
        var type = Nullable.GetUnderlyingType(typeof(TValue)) ?? typeof(TValue);
        var isObjectOrString = type == typeof(object) || type == typeof(string);
        if (isObjectOrString || type.IsAssignableTo(typeof(IStructuralComparable)))
        {
            return Comparer<TValue>.Create(static (left, right) => PartComparer.Instance.Compare(left: left, right: right));
        }
        return Comparer<TValue>.Default;
    }

    /// <summary>Compares values, or the parts of tuples, which .NET passes as objects.</summary>
    private sealed class PartComparer : IComparer
    {
        internal static readonly PartComparer Instance = new();

        public int Compare(object? left, object? right)
        {
            return (left, right) switch
            {
                (string text, string other) => string.CompareOrdinal(strA: text, strB: other),
                (IStructuralComparable tuple, not null) => tuple.CompareTo(right, this),
                _ => System.Collections.Comparer.Default.Compare(a: left, b: right),
            };
        }
    }
}

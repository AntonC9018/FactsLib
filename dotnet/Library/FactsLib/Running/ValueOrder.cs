using System.Collections;
using System.Collections.Concurrent;
using System.Reflection;
using System.Runtime.CompilerServices;

namespace FactsLib;

/// <summary>
/// The default order of values, except that strings are compared by their characters, also in a tuple. So it does not
/// depend on the culture of the computer.
/// </summary>
internal static class ValueOrder
{
    /// <exception cref="ArgumentException">Values of the type have no order.</exception>
    internal static IComparer<TValue> Of<TValue>()
    {
        if (FindUnordered(typeof(TValue)) is { } unordered)
        {
            const string advice = "If it is an accessor, read its value with GetValue()";
            var message = $"The facts cannot be sorted by values of type {unordered}, which have no order. {advice}.";
            throw new ArgumentException(message);
        }
        if (MayHaveStrings(typeof(TValue)))
        {
            return Comparer<TValue>.Create(static (left, right) => PartComparer.Instance.Compare(left: left, right: right));
        }
        return Comparer<TValue>.Default;
    }

    private static bool MayHaveStrings(Type type)
    {
        var value = Nullable.GetUnderlyingType(type) ?? type;
        var isObjectOrString = value == typeof(object) || value == typeof(string);
        if (isObjectOrString || value.IsAssignableTo(typeof(IStructuralComparable)))
        {
            return true;
        }
        return false;
    }

    /// <summary>Returns the type, or a part of the tuple that it is, if its values have no order.</summary>
    private static Type? FindUnordered(Type type)
    {
        var value = Nullable.GetUnderlyingType(type) ?? type;
        if (value.IsAssignableTo(typeof(ITuple)))
        {
            foreach (var part in value.GetGenericArguments())
            {
                if (FindUnordered(part) is { } unordered)
                {
                    return unordered;
                }
            }
            return null;
        }
        // The value of an object says which order it has.
        if (value == typeof(object))
        {
            return null;
        }
        Type[] orders =
        [
            typeof(IComparable),
            typeof(IComparable<>).MakeGenericType(value),
            typeof(IStructuralComparable),
        ];
        if (Array.Exists(orders, value.IsAssignableTo))
        {
            return null;
        }
        return value;
    }

    /// <summary>Compares values, or the parts of tuples, which .NET passes as objects.</summary>
    private sealed class PartComparer : IComparer
    {
        internal static readonly PartComparer Instance = new();

        /// <summary>The default comparers of types that only have a generic order.</summary>
        private static readonly ConcurrentDictionary<Type, IComparer> Generic = new();

        public int Compare(object? left, object? right)
        {
            return (left, right) switch
            {
                (string text, string other) => string.CompareOrdinal(strA: text, strB: other),
                (IStructuralComparable tuple, not null) => tuple.CompareTo(right, this),
                (null, _) or (_, null) or (IComparable, _) => Comparer.Default.Compare(a: left, b: right),
                _ => CompareGeneric(left: left, right: right),
            };
        }

        private static int CompareGeneric(object left, object right)
        {
            var comparer = Generic.GetOrAdd(left.GetType(), FindGeneric);
            return comparer.Compare(x: left, y: right);
        }

        private static IComparer FindGeneric(Type type)
        {
            var comparer = typeof(Comparer<>).MakeGenericType(type);
            var property = comparer.GetProperty(
                name: nameof(Comparer<int>.Default),
                bindingAttr: BindingFlags.Public | BindingFlags.Static);
            return (IComparer) property!.GetValue(null)!;
        }
    }
}

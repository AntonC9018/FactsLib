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
        if (NeedsPartComparer(typeof(TValue)))
        {
            return Comparer<TValue>.Create(static (left, right) => PartComparer.Instance.Compare(left: left, right: right));
        }
        return Comparer<TValue>.Default;
    }

    /// <summary>Whether values may be or have strings, or parts whose order .NET would not find.</summary>
    private static bool NeedsPartComparer(Type type)
    {
        var value = Nullable.GetUnderlyingType(type) ?? type;
        if (!IsTuple(value))
        {
            var mayBeString = value.IsAssignableFrom(typeof(string));
            return mayBeString;
        }
        // A tuple that is a class compares its parts as objects, which must have an order that is not generic.
        var needsPartComparer = !value.IsValueType || Array.Exists(value.GetGenericArguments(), NeedsPartComparer);
        return needsPartComparer;
    }

    /// <summary>Whether it is a tuple of .NET. Those of others have the order that they declare, if any.</summary>
    private static bool IsTuple(Type type) =>
        type.IsAssignableTo(typeof(ITuple)) && type.IsAssignableTo(typeof(IStructuralComparable));

    /// <summary>Returns the type, or a part of the tuple that it is, if its values have no order.</summary>
    private static Type? FindUnordered(Type type)
    {
        var value = Nullable.GetUnderlyingType(type) ?? type;
        if (IsTuple(value))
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

        /// <summary>The default comparers of pairs of types that only have a generic order.</summary>
        private static readonly ConcurrentDictionary<TypePair, IComparer> Generic = new();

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
            var comparer = Generic.GetOrAdd(new TypePair(Left: left.GetType(), Right: right.GetType()), FindGeneric);
            return comparer.Compare(x: left, y: right);
        }

        private static IComparer FindGeneric(TypePair types)
        {
            // A base type or an interface may have the order.
            var ordered = types.Left
                .GetInterfaces()
                .Where(static found => found.IsGenericType && found.GetGenericTypeDefinition() == typeof(IComparable<>))
                .Select(static found => found.GetGenericArguments()[0])
                .Where(type => types.Left.IsAssignableTo(type) && types.Right.IsAssignableTo(type))
                .OrderByDescending(type => type == types.Left)
                .FirstOrDefault();
            if (ordered is null)
            {
                var message = $"A value of type {types.Left} and one of type {types.Right} have no order.";
                throw new ArgumentException(message);
            }
            var comparer = typeof(Comparer<>).MakeGenericType(ordered);
            var property = comparer.GetProperty(
                name: nameof(Comparer<int>.Default),
                bindingAttr: BindingFlags.Public | BindingFlags.Static);
            return (IComparer) property!.GetValue(null)!;
        }

        private readonly record struct TypePair(Type Left, Type Right);
    }
}

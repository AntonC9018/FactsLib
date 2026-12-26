using System.Globalization;
using System.Runtime.CompilerServices;

namespace FactsLib.Tests;

public sealed class ValueOrderTests
{
    [Fact]
    public void StringsAreComparedByTheirCharactersAlsoInATuple()
    {
        // In a dictionary, "a" comes before "B".
        var culture = CultureInfo.GetCultureInfo("en-US");
        var order = string.Compare(strA: "a", strB: "B", culture, CompareOptions.None);
        Assert.True(order < 0);

        AssertOrder(null, "B", "a");
        AssertOrder<object?>(null, "B", "a");
        AssertOrder((1, "B"), (1, "a"), (2, "A"));
        AssertOrder((1, (null, 5)), (1, ("B", 5)), (1, ("a", 4)), (1, ("a", 5)));
        AssertOrder<(string, int)?>(null, ("B", 2), ("a", 1));
        var one = new SampleOrder(1);
        var two = new SampleOrder(2);
        AssertOrder([one, two]);
        AssertOrder((one, "B"), (one, "a"), (two, "A"));
        AssertOrder<IComparable>("B", "a");
        AssertOrder((1, 1), (1, 2), (2, 0));
        var oneUpper = Tuple.Create(one, "B");
        var oneLower = Tuple.Create(one, "a");
        var twoUpper = Tuple.Create(two, "A");
        AssertOrder([oneUpper, oneLower, twoUpper]);
    }

    [Fact]
    public void TheOrderOfAnInterfaceOrBaseTypeCounts()
    {
        IOrder one = new OrderedItem(1);
        IOrder two = new OtherOrderedItem(2);
        AssertOrder([one, two]);
        AssertOrder((one, 1), (one, 2), (two, 0));
        AssertOrder((one, "B"), (one, "a"), (two, "A"));
        AssertOrder<object>(one, two);
        var left = Tuple.Create(one, 1);
        var right = Tuple.Create(two, 0);
        AssertOrder([left, right]);
    }

    [Fact]
    public void ValuesWithoutAnOrderAreRefusedAlsoIfThereIsNothingToCompare()
    {
        AssertRefused<Accessor<string>>();
        AssertRefused<Accessor<string>?>();
        AssertRefused<(int, Accessor<string>)>();
        AssertRefused<(int, int, int, int, int, int, int, SampleKey)>();
        AssertRefused<byte[]>();
        AssertRefused<Accessor<string>[]>();
        AssertRefused<(int, byte[])>();
        AssertRefused<UnorderedTuple<int>>();
    }

    private static void AssertRefused<TValue>()
    {
        var error = Assert.Throws<ArgumentException>(static () => ValueOrder.Of<TValue>());
        Assert.Contains(expectedSubstring: "have no order", actualString: error.Message);
    }

    private static void AssertOrder<TValue>(params TValue[] sorted)
    {
        var comparer = ValueOrder.Of<TValue>();
        for (var i = 0; i < sorted.Length; i++)
        {
            for (var j = 0; j < sorted.Length; j++)
            {
                var order = comparer.Compare(x: sorted[i], y: sorted[j]);
                var sign = Math.Sign(order);
                Assert.Equal(expected: i.CompareTo(j), actual: sign);
            }
        }
    }

    private interface IOrder : IComparable<IOrder>
    {
        int Value { get; }

        int IComparable<IOrder>.CompareTo(IOrder? other) => Value.CompareTo(other?.Value);
    }

    private sealed record OrderedItem(int Value) : IOrder;

    private sealed record OtherOrderedItem(int Value) : IOrder;

    /// <summary>A tuple that is not one of .NET, and has no order.</summary>
    private sealed class UnorderedTuple<T> : ITuple
    {
        public int Length => 0;

        public object? this[int index] => null;
    }

    private readonly record struct SampleOrder(int Value) : IComparable<SampleOrder>
    {
        public int CompareTo(SampleOrder other) => Value.CompareTo(other.Value);
    }
}

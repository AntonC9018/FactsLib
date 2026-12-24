using System.Globalization;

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
        var first = new SampleOrder(Value: 1);
        var second = new SampleOrder(Value: 2);
        AssertOrder(first, second);
    }

    private static void AssertOrder<TValue>(params TValue[] sorted)
    {
        var comparer = ValueOrder<TValue>.Comparer;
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

    private readonly record struct SampleOrder(int Value) : IComparable<SampleOrder>
    {
        public int CompareTo(SampleOrder other) => Value.CompareTo(other.Value);
    }
}

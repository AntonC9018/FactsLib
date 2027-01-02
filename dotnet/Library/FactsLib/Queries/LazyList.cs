using System.Collections;

namespace FactsLib;

/// <summary>A list whose items are made each time they are read.</summary>
internal sealed class LazyList<T>(uint count, Func<uint, T> read) : IReadOnlyList<T>
{
    public int Count { get; } = checked((int) count);

    public T this[int index]
    {
        get
        {
            ArgumentOutOfRangeException.ThrowIfNegative(index);
            ArgumentOutOfRangeException.ThrowIfGreaterThanOrEqual(value: index, other: Count);
            return read((uint) index);
        }
    }

    public IEnumerator<T> GetEnumerator()
    {
        for (var i = 0; i < Count; i++)
        {
            yield return this[i];
        }
    }

    IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();
}

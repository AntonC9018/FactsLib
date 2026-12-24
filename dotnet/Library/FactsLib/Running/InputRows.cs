namespace FactsLib;

/// <summary>The rows of the facts that a job reads for a set lookup, in the order in which they are enumerated.</summary>
internal readonly struct InputRows
{
    private readonly ChunkState? _chunk;
    private readonly uint _job;
    private readonly InputSchema? _input;
    /// <summary>The indexes that the engine knows the rows by, or null if they are in its order.</summary>
    private readonly int[]? _order;

    internal InputRows(ChunkState chunk, uint job, InputSchema input)
    {
        input.RequireSearch<SetLookupSchema>();
        _chunk = chunk;
        _job = job;
        _input = input;
        Count = chunk.CountInput(job, input);
    }

    private InputRows(InputRows rows, int[] order)
    {
        this = rows;
        _order = order;
    }

    internal int Count { get; }

    internal RowLocation this[int index]
    {
        get
        {
            ArgumentOutOfRangeException.ThrowIfNegative(index);
            ArgumentOutOfRangeException.ThrowIfGreaterThanOrEqual(index, Count);
            return _chunk!.GetInputRow(_job, _input!, FindEngineIndex(index));
        }
    }

    /// <param name="values">The value of each row, in the current order.</param>
    internal InputRows SortedBy<TValue>(TValue[] values)
    {
        // The order must not depend on the culture of the computer.
        var comparer = typeof(TValue) == typeof(string)
            ? (IComparer<TValue>) (object) StringComparer.Ordinal
            : Comparer<TValue>.Default;
        var order = Enumerable.Range(start: 0, count: Count)
            .OrderBy(index => values[index], comparer)
            .Select(FindEngineIndex)
            .ToArray();
        return new InputRows(this, order);
    }

    private int FindEngineIndex(int index) => _order is null ? index : _order[index];
}

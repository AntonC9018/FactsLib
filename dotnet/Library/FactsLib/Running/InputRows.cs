namespace FactsLib;

/// <summary>The rows of the facts that a job reads for a set lookup, in the order in which they are enumerated.</summary>
internal readonly struct InputRows
{
    private readonly ChunkState? _chunk;
    private readonly uint _job;
    private readonly InputSchema? _input;
    private readonly int _count;
    /// <summary>The indexes that the engine knows the rows by, or null if they are in its order.</summary>
    private readonly int[]? _order;

    internal InputRows(ChunkState chunk, uint job, InputSchema input)
    {
        input.RequireSearch<SetLookupSchema>();
        _chunk = chunk;
        _job = job;
        _input = input;
        _count = chunk.CountInput(job, input);
    }

    private InputRows(InputRows rows, int[] order)
    {
        this = rows;
        _order = order;
    }

    /// <exception cref="ObjectDisposedException">The chunk has ended.</exception>
    internal int Count
    {
        get
        {
            _chunk?.ThrowIfEnded();
            return _count;
        }
    }

    internal RowLocation this[int index]
    {
        get
        {
            ArgumentOutOfRangeException.ThrowIfNegative(index);
            ArgumentOutOfRangeException.ThrowIfGreaterThanOrEqual(index, _count);
            return _chunk!.GetInputRow(_job, _input!, FindEngineIndex(index));
        }
    }

    /// <param name="value">Reads the value of the row at a position, in the current order.</param>
    internal InputRows SortedBy<TValue>(Func<int, TValue> value)
    {
        // Before any value is read, so that values without an order are always refused.
        var comparer = ValueOrder.Of<TValue>();
        var order = new int[Count];
        var values = new TValue[order.Length];
        for (var i = 0; i < order.Length; i++)
        {
            order[i] = i;
            values[i] = value(i);
        }
        order = [.. order.OrderBy(index => values[index], comparer)];
        for (var i = 0; i < order.Length; i++)
        {
            order[i] = FindEngineIndex(order[i]);
        }
        return new InputRows(this, order);
    }

    private int FindEngineIndex(int index) => _order is null ? index : _order[index];
}

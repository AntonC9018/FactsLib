using System.Collections;

namespace FactsLib;

/// <summary>
/// The facts that a set lookup finds. A job reads them in place, until the chunk ends, in no guaranteed order.
/// Enumerating it with <c>foreach</c> allocates nothing.
/// </summary>
public readonly struct FactCollection<TFact> : IReadOnlyList<Accessor<TFact>> where TFact : notnull
{
    private readonly InputRows _rows;

    internal FactCollection(InputRows rows)
    {
        _rows = rows;
    }

    /// <summary>How many facts there are.</summary>
    public int Count => _rows.Count;

    /// <summary>Reads the fact at a position, starting at 0.</summary>
    public Accessor<TFact> this[int index] => _rows[index].ToFact<TFact>();

    /// <summary>
    /// Returns the same facts from the least to the greatest value. It copies no facts, only their order. Facts with
    /// the same value keep their order. Strings are compared by their characters, regardless of the culture, also if
    /// they are in a tuple.
    /// </summary>
    /// <param name="value">Reads the value to sort by, once for each fact.</param>
    /// <exception cref="ArgumentException">
    /// The values have no order. Text read in place is one of these, and <c>GetValue()</c> makes it a string.
    /// </exception>
    public FactCollection<TFact> SortedBy<TValue>(Func<Accessor<TFact>, TValue> value)
    {
        ArgumentNullException.ThrowIfNull(value);
        var values = new TValue[Count];
        for (var i = 0; i < values.Length; i++)
        {
            values[i] = value(this[i]);
        }
        return new(_rows.SortedBy(values));
    }

    /// <summary>Enumerates the facts without allocating.</summary>
    public Enumerator GetEnumerator() => new(this);

    IEnumerator<Accessor<TFact>> IEnumerable<Accessor<TFact>>.GetEnumerator() => GetEnumerator();

    IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();

    /// <summary>Enumerates the facts of a <see cref="FactCollection{TFact}" />.</summary>
    public struct Enumerator : IEnumerator<Accessor<TFact>>
    {
        private readonly FactCollection<TFact> _facts;
        private int _index;

        internal Enumerator(FactCollection<TFact> facts)
        {
            _facts = facts;
            _index = -1;
        }

        /// <summary>The current fact.</summary>
        public readonly Accessor<TFact> Current => _facts[_index];

        readonly object IEnumerator.Current => Current;

        /// <summary>Moves to the next fact. Returns false at the end.</summary>
        public bool MoveNext()
        {
            if (_index < _facts.Count)
            {
                _index++;
            }
            return _index < _facts.Count;
        }

        /// <summary>Moves back to before the first fact.</summary>
        public void Reset() => _index = -1;

        /// <summary>Does nothing.</summary>
        public readonly void Dispose()
        {
        }
    }
}

/// <summary>The same as <see cref="FactCollection{TFact}" /> for a rule without classes.</summary>
public readonly struct FactCollection : IReadOnlyList<Accessor>
{
    private readonly InputRows _rows;

    internal FactCollection(InputRows rows)
    {
        _rows = rows;
    }

    /// <inheritdoc cref="FactCollection{TFact}.Count" />
    public int Count => _rows.Count;

    /// <inheritdoc cref="FactCollection{TFact}.this" />
    public Accessor this[int index] => _rows[index].ToFact();

    /// <inheritdoc cref="FactCollection{TFact}.SortedBy" />
    public FactCollection SortedBy<TValue>(Func<Accessor, TValue> value)
    {
        ArgumentNullException.ThrowIfNull(value);
        var values = new TValue[Count];
        for (var i = 0; i < values.Length; i++)
        {
            values[i] = value(this[i]);
        }
        return new(_rows.SortedBy(values));
    }

    /// <inheritdoc cref="FactCollection{TFact}.GetEnumerator" />
    public Enumerator GetEnumerator() => new(this);

    IEnumerator<Accessor> IEnumerable<Accessor>.GetEnumerator() => GetEnumerator();

    IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();

    /// <summary>Enumerates the facts of a <see cref="FactCollection" />.</summary>
    public struct Enumerator : IEnumerator<Accessor>
    {
        private readonly FactCollection _facts;
        private int _index;

        internal Enumerator(FactCollection facts)
        {
            _facts = facts;
            _index = -1;
        }

        /// <summary>The current fact.</summary>
        public readonly Accessor Current => _facts[_index];

        readonly object IEnumerator.Current => Current;

        /// <summary>Moves to the next fact. Returns false at the end.</summary>
        public bool MoveNext()
        {
            if (_index < _facts.Count)
            {
                _index++;
            }
            return _index < _facts.Count;
        }

        /// <summary>Moves back to before the first fact.</summary>
        public void Reset() => _index = -1;

        /// <summary>Does nothing.</summary>
        public readonly void Dispose()
        {
        }
    }
}

using System.Collections;

namespace FactsLib;

/// <summary>The candidates that a collision holds back. Enumerating it with <c>foreach</c> allocates nothing.</summary>
/// <typeparam name="TCandidate"><see cref="Candidate" /> or <see cref="Candidate{TFact}" />.</typeparam>
public readonly struct CandidateList<TCandidate> : IReadOnlyList<TCandidate>
{
    private readonly CollisionRow _collision;
    private readonly Func<CandidateRow, TCandidate> _wrap;

    internal CandidateList(CollisionRow collision, Func<CandidateRow, TCandidate> wrap)
    {
        _collision = collision;
        _wrap = wrap;
        // The holder is not in the list.
        Count = checked((int) collision.Read().CandidateCount - 1);
    }

    /// <inheritdoc />
    public int Count { get; }

    /// <inheritdoc />
    public TCandidate this[int index]
    {
        get
        {
            ArgumentOutOfRangeException.ThrowIfNegative(index);
            ArgumentOutOfRangeException.ThrowIfGreaterThanOrEqual(value: index, other: Count);
            var row = _collision.GetCandidate((uint) index + 1);
            return _wrap(row);
        }
    }

    /// <summary>Enumerates the candidates in the order in which they would take over.</summary>
    public Enumerator GetEnumerator() => new(this);

    IEnumerator<TCandidate> IEnumerable<TCandidate>.GetEnumerator() => GetEnumerator();

    IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();

    /// <summary>Enumerates a <see cref="CandidateList{TCandidate}" />.</summary>
    public struct Enumerator : IEnumerator<TCandidate>
    {
        private readonly CandidateList<TCandidate> _list;
        private int _index = -1;

        internal Enumerator(CandidateList<TCandidate> list)
        {
            _list = list;
        }

        /// <inheritdoc />
        public readonly TCandidate Current => _list[_index];

        readonly object? IEnumerator.Current => Current;

        /// <inheritdoc />
        public bool MoveNext()
        {
            _index++;
            return _index < _list.Count;
        }

        /// <inheritdoc />
        public void Reset() => _index = -1;

        /// <inheritdoc />
        public readonly void Dispose()
        {
        }
    }
}

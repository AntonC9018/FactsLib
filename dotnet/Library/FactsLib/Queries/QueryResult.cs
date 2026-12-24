using System.Collections.Concurrent;
using System.Runtime.CompilerServices;

namespace FactsLib;

/// <summary>
/// The results of a query, which are read from the database while they are enumerated. They stay readable until
/// this is disposed, or the engine is.
/// </summary>
/// <remarks>
/// Enumerating it again returns the same results, and reads only those from the database that were not read yet.
/// </remarks>
public sealed class QueryResult<T> : IAsyncEnumerable<T>, IAsyncDisposable
{
    private readonly QueryPages _pages;
    private readonly Func<QueryPage, uint, T> _readRow;
    private readonly Func<T, bool>? _filter;
    private readonly CancellationToken _ct;

    /// <summary>
    /// What the filter first said about the rows of each page. It can use variables that change, and enumerating again
    /// must return the same results.
    /// </summary>
    private readonly ConcurrentDictionary<int, FilterAnswer[]> _answers = new();

    /// <param name="pages">The pages of the query, which this disposes.</param>
    /// <param name="readRow">Makes the result from its row.</param>
    /// <param name="filter">What the engine could not check. Null accepts every row.</param>
    /// <param name="ct">Stops reading.</param>
    internal QueryResult(
        QueryPages pages,
        Func<QueryPage, uint, T> readRow,
        Func<T, bool>? filter,
        CancellationToken ct)
    {
        _pages = pages;
        _readRow = readRow;
        _filter = filter;
        _ct = ct;
    }

    /// <summary>Enumerates the results from the first one.</summary>
    /// <param name="cancellationToken">Stops this enumeration, like the token that the query was given.</param>
    public IAsyncEnumerator<T> GetAsyncEnumerator(CancellationToken cancellationToken = default)
    {
        return Enumerate(_ct)
            .GetAsyncEnumerator(cancellationToken);
    }

    /// <summary>Ends the query. Reading its results is an error from then on.</summary>
    /// <exception cref="InvalidOperationException">
    /// The next result was still being read, and that was not awaited. It was stopped, and this is disposed.
    /// </exception>
    public ValueTask DisposeAsync() => _pages.DisposeAsync();

    private async IAsyncEnumerable<T> Enumerate([EnumeratorCancellation] CancellationToken ct)
    {
        for (var index = 0; ; index++)
        {
            var page = await _pages.Get(index, ct)
                .ConfigureAwait(false);
            if (page is null)
            {
                yield break;
            }

            var rowCount = page.GetRowCount();
            var answers = _filter is null ? null : _answers.GetOrAdd(index, _ => new FilterAnswer[rowCount]);
            for (uint row = 0; row < rowCount; row++)
            {
                ct.ThrowIfCancellationRequested();
                _pages.ThrowIfClosed();
                var result = _readRow(page, row);
                if (answers is null || IsAccepted(result, ref answers[row]))
                {
                    yield return result;
                }
            }
        }
    }

    /// <summary>
    /// Asks the filter, unless there is an answer. Enumerations at the same time can both ask, and then the first
    /// answer counts for both.
    /// </summary>
    private bool IsAccepted(T result, ref FilterAnswer saved)
    {
        if (saved == FilterAnswer.None)
        {
            var answer = _filter!(result) ? FilterAnswer.Accepted : FilterAnswer.Rejected;
            Interlocked.CompareExchange(location1: ref saved, value: answer, comparand: FilterAnswer.None);
        }
        return saved == FilterAnswer.Accepted;
    }

    private enum FilterAnswer
    {
        None = 0,
        Accepted,
        Rejected,
    }
}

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
    private readonly QueryPages<T> _pages;
    private readonly CancellationToken _ct;

    /// <param name="name">The method that the host called.</param>
    /// <param name="partition">What the query reads. It must stay open to enumerate, but not to read results.</param>
    /// <param name="open">Opens the query in the engine.</param>
    /// <param name="readPage">Reads the next page, or returns null after the last one.</param>
    /// <param name="ct">Stops reading.</param>
    internal QueryResult(
        string name,
        Partition partition,
        OpenQuery open,
        Func<PageRequest, ResultPage<T>?> readPage,
        CancellationToken ct)
    {
        _pages = new QueryPages<T>(name, partition, open, readPage);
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
            page.Use();

            for (uint row = 0; row < page.Count; row++)
            {
                ct.ThrowIfCancellationRequested();
                _pages.ThrowIfClosed();
                if (page.IsAccepted(row))
                {
                    yield return page.Read(row);
                }
            }
        }
    }
}

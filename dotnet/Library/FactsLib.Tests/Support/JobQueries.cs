namespace FactsLib.Tests;

/// <summary>What the tests of queries of jobs share.</summary>
internal static class JobQueries
{
    /// <summary>The states of which each job has one.</summary>
    internal static readonly JobStates AllStates =
        JobStates.UpToDate | JobStates.PotentiallyAffected | JobStates.Stale;

    /// <summary>Returns the text of each row, and disposes the result.</summary>
    internal static async Task<List<string>> Print<T>(QueryResult<T> result)
    {
        await using (result)
        {
            return await result
                .Select(static row => row!.ToString()!)
                .ToListAsync(TestContext.Current.CancellationToken);
        }
    }
}

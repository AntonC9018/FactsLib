using FactsLib.Native;

namespace FactsLib;

/// <summary>Whether something that the facts of a file depend on changed since.</summary>
public readonly record struct Freshness
{
    private readonly FactsFreshness _flags;

    internal Freshness(FactsFreshness flags)
    {
        _flags = flags;
    }

    /// <summary>Whether nothing that is known can change the facts.</summary>
    public bool IsUpToDate => _flags == FactsFreshness.None;

    /// <summary>
    /// Whether the job that output a fact must run, or one that it depends on must. The fact can stay the same.
    /// </summary>
    public bool JobMayRun => (_flags & FactsFreshness.JobMayRun) != 0;

    /// <summary>
    /// Whether the user entered a fact, and the jobs output something else since. See
    /// <see cref="Partition.QueryOutdatedManualEntries{TFact}(CancellationToken)" />.
    /// </summary>
    public bool IsOutdatedManualEntry => (_flags & FactsFreshness.OutdatedManualEntry) != 0;
}

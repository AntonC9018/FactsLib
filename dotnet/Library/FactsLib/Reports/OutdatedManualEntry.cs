using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// A manual entry whose jobs now output something else than when the user entered it, so that it may no longer be
/// needed. It can be read until the query result or the engine is disposed.
/// </summary>
public readonly struct OutdatedManualEntry<TFact> where TFact : notnull
{
    private readonly OutdatedManualEntryRow _row;

    internal OutdatedManualEntry(OutdatedManualEntryRow row)
    {
        _row = row;
    }

    /// <summary>What the user entered.</summary>
    public ManualEntry<TFact> Entry => new(_row.Entry);

    /// <summary>What the jobs output when the entry was saved, or null if none output the fact.</summary>
    public Accessor<TFact>? JobsThen => _row.JobsThen?.ToFact<TFact>();

    /// <summary>What the jobs output now, or null if none outputs the fact.</summary>
    public Accessor<TFact>? JobsNow => _row.JobsNow?.ToFact<TFact>();
}

/// <inheritdoc cref="OutdatedManualEntry{TFact}" />
public readonly struct OutdatedManualEntry
{
    private readonly OutdatedManualEntryRow _row;

    internal OutdatedManualEntry(OutdatedManualEntryRow row)
    {
        _row = row;
    }

    /// <inheritdoc cref="OutdatedManualEntry{TFact}.Entry" />
    public ManualEntry Entry => new(_row.Entry);

    /// <inheritdoc cref="OutdatedManualEntry{TFact}.JobsThen" />
    public Accessor? JobsThen => _row.JobsThen?.ToFact();

    /// <inheritdoc cref="OutdatedManualEntry{TFact}.JobsNow" />
    public Accessor? JobsNow => _row.JobsNow?.ToFact();
}

/// <summary>A row of a page of outdated manual entries.</summary>
internal readonly struct OutdatedManualEntryRow(QueryPage page, uint index)
{
    internal ManualEntryRow Entry => new(page, index, isOutdated: true);

    internal RowLocation? JobsThen
    {
        get
        {
            var row = Read();
            return row.HasThen ? page.GetJobsFact(row.Then) : null;
        }
    }

    internal RowLocation? JobsNow
    {
        get
        {
            var row = Read();
            return row.HasNow ? page.GetJobsFact(row.Now) : null;
        }
    }

    private NativeOutdatedManualEntry Read()
    {
        if (page is null)
        {
            throw new InvalidOperationException("The outdated manual entry is not initialized.");
        }
        return page.ReadOutdatedManualEntry(index);
    }
}

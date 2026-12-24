using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// What a user entered for a derived fact. It counts instead of what jobs output. It can be read until the query
/// result or the engine is disposed.
/// </summary>
public readonly struct ManualEntry<TFact> where TFact : notnull
{
    private readonly ManualEntryRow _row;

    internal ManualEntry(ManualEntryRow row)
    {
        _row = row;
    }

    /// <summary>The fact, of which only the key can be read.</summary>
    public Accessor<TFact> Key => _row.Key.ToFact<TFact>();

    /// <summary>What the user entered, or null if they retracted the fact.</summary>
    public Accessor<TFact>? Fact => _row.Fact?.ToFact<TFact>();

    /// <summary>The note that was saved with the entry, or null if there is none.</summary>
    public string? Note => _row.Note;

    /// <summary>When the entry was saved.</summary>
    public DateTimeOffset EnteredAt => _row.EnteredAt;

    /// <inheritdoc />
    public override string ToString() => Fact?.ToString() ?? $"No {Key}";
}

/// <inheritdoc cref="ManualEntry{TFact}" />
public readonly struct ManualEntry
{
    private readonly ManualEntryRow _row;

    internal ManualEntry(ManualEntryRow row)
    {
        _row = row;
    }

    /// <inheritdoc cref="ManualEntry{TFact}.Key" />
    public Accessor Key => _row.Key.ToFact();

    /// <inheritdoc cref="ManualEntry{TFact}.Fact" />
    public Accessor? Fact => _row.Fact?.ToFact();

    /// <inheritdoc cref="ManualEntry{TFact}.Note" />
    public string? Note => _row.Note;

    /// <inheritdoc cref="ManualEntry{TFact}.EnteredAt" />
    public DateTimeOffset EnteredAt => _row.EnteredAt;

    /// <inheritdoc />
    public override string ToString() => Fact?.ToString() ?? $"No {Key}";
}

/// <summary>A row of a page of manual entries, or of outdated ones.</summary>
internal readonly struct ManualEntryRow(QueryPage page, uint index, bool isOutdated)
{
    internal RowLocation Key => new(RequirePage().Keys, index);

    internal RowLocation? Fact
    {
        get
        {
            if (Read().IsRetraction)
            {
                return null;
            }
            return new RowLocation(page.Facts, index);
        }
    }

    internal string? Note
    {
        get
        {
            var note = Read()
                .Note
                .ToString();
            GC.KeepAlive(page);
            if (note.Length == 0)
            {
                return null;
            }
            return note;
        }
    }

    internal DateTimeOffset EnteredAt => PropertyCodec.FromUnixTicks(Read().EnteredAt.Ticks);

    private NativeManualEntry Read()
    {
        var alive = RequirePage();
        if (isOutdated)
        {
            var outdated = alive.ReadOutdatedManualEntry(index);
            return outdated.Entry;
        }
        return alive.ReadManualEntry(index);
    }

    private QueryPage RequirePage() =>
        page ?? throw new InvalidOperationException("The manual entry is not initialized.");
}

using FactsLib.Native;

namespace FactsLib;

/// <summary>A query on the facts of one kind.</summary>
/// <param name="Name">The method that the host calls.</param>
/// <param name="Open">Opens the query in the engine.</param>
/// <param name="FindFact">
/// Finds the fact that a result is about, for the part of a filter that the library checks. That part can need more
/// than the key, and then a result without a whole fact is left out.
/// </param>
internal sealed record FactQuery(string Name, OpenFactQuery Open, Func<QueryPage, uint, bool, RowLocation?> FindFact)
{
    internal static FactQuery AllCurrent { get; } = new(
        nameof(Partition.QueryAllCurrent),
        NativeMethods.QueryCurrent,
        static (page, index, _) => new RowLocation(page.Facts, index));

    internal static FactQuery Current { get; } = AllCurrent with
    {
        Name = nameof(Partition.QueryCurrent),
    };

    internal static FactQuery ManualEntries { get; } = new(
        nameof(Partition.QueryManualEntries),
        NativeMethods.QueryManualEntries,
        static (page, index, usesOnlyKey) => FindEntered(new ManualEntryRow(page, index, isOutdated: false), usesOnlyKey));

    internal static FactQuery OutdatedManualEntries { get; } = new(
        nameof(Partition.QueryOutdatedManualEntries),
        NativeMethods.QueryOutdatedManualEntries,
        static (page, index, usesOnlyKey) => FindEntered(new ManualEntryRow(page, index, isOutdated: true), usesOnlyKey));

    internal static FactQuery Collisions { get; } = new(
        nameof(Partition.QueryCollisions),
        NativeMethods.QueryCollisions,
        static (page, index, _) => new RowLocation(page.Keys, index));

    /// <summary>Returns null if the filter needs the whole fact, but the user retracted it.</summary>
    private static RowLocation? FindEntered(ManualEntryRow entry, bool usesOnlyKey) =>
        usesOnlyKey ? entry.Key : entry.Fact;
}

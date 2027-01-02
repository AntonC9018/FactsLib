using FactsLib.Native;

namespace FactsLib;

/// <summary>A query on the facts of one kind.</summary>
/// <param name="Name">The method that the host calls.</param>
/// <param name="Open">Opens the query in the engine.</param>
/// <param name="Read">Reads the next page, or returns null after the last one.</param>
/// <param name="FindFact">
/// Finds the fact that a result is about, for the part of a filter that the library checks. That part can need more
/// than the key, and then a result without a whole fact is left out.
/// </param>
internal sealed record FactQuery<TPage>(
    string Name,
    OpenFactQuery Open,
    Func<PageRequest, KindSchema, TPage?> Read,
    Func<TPage, uint, bool, RowLocation?> FindFact)
    where TPage : FactPage;

internal static class FactQueries
{
    internal static FactQuery<CurrentFactsPage> AllCurrent { get; } = new(
        nameof(Partition.QueryAllCurrent),
        NativeMethods.QueryCurrent,
        CurrentFactsPage.Read,
        static (page, index, _) => new RowLocation(page.Facts, index));

    internal static FactQuery<CurrentFactsPage> Current { get; } = AllCurrent with
    {
        Name = nameof(Partition.QueryCurrent),
    };

    internal static FactQuery<ManualEntryPage> ManualEntries { get; } = new(
        nameof(Partition.QueryManualEntries),
        NativeMethods.QueryManualEntries,
        ManualEntryPage.Read,
        static (page, index, usesOnlyKey) => FindEntered(new ManualEntryRow(page, index), usesOnlyKey));

    internal static FactQuery<OutdatedManualEntryPage> OutdatedManualEntries { get; } = new(
        nameof(Partition.QueryOutdatedManualEntries),
        NativeMethods.QueryOutdatedManualEntries,
        OutdatedManualEntryPage.Read,
        static (page, index, usesOnlyKey) => FindEntered(new ManualEntryRow(page, index), usesOnlyKey));

    internal static FactQuery<CollisionPage> Collisions { get; } = new(
        nameof(Partition.QueryCollisions),
        NativeMethods.QueryCollisions,
        CollisionPage.Read,
        static (page, index, _) => new RowLocation(page.Keys, index));

    /// <summary>Returns null if the filter needs the whole fact, but the user retracted it.</summary>
    private static RowLocation? FindEntered(ManualEntryRow entry, bool usesOnlyKey) =>
        usesOnlyKey ? entry.Key : entry.Fact;
}

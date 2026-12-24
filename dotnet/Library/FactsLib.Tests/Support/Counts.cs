namespace FactsLib.Tests;

/// <summary>Makes <see cref="ChangeCounts" /> from only those counts that are not 0.</summary>
internal static class Counts
{
    internal static ChangeCounts Of(
        int added = 0,
        int changed = 0,
        int retracted = 0,
        int unchanged = 0,
        int manualEntries = 0,
        int withdrawnEntries = 0,
        int rerunRequests = 0)
    {
        return new ChangeCounts(
            Added: added,
            Changed: changed,
            Retracted: retracted,
            Unchanged: unchanged,
            ManualEntries: manualEntries,
            WithdrawnEntries: withdrawnEntries,
            RerunRequests: rerunRequests);
    }
}

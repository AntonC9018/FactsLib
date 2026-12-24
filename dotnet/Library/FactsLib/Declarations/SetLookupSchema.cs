using FactsLib.Native;

namespace FactsLib;

/// <summary>How a job searches for all facts of an input.</summary>
internal sealed class SetLookupSchema(RuleSchema rule, string inputName) : SearchSchema(rule, inputName)
{
    private readonly List<MatchSchema> _matches = [];

    internal IReadOnlyList<MatchSchema> Matches => _matches;

    /// <summary>Whether a job waits while there are no such facts.</summary>
    internal bool IsBlockedIfEmpty { get; private set; }

    internal void AddMatch(MatchSchema match)
    {
        ThrowIfFrozen();
        _matches.Add(match);
    }

    internal void BlockIfEmpty()
    {
        ThrowIfFrozen();
        IsBlockedIfEmpty = true;
    }
}

/// <summary>When a fact belongs to a fact of an earlier set.</summary>
/// <param name="Set">The earlier set.</param>
/// <param name="Conditions">Compare the two facts. Their source is the set.</param>
/// <param name="NullChecks">Checks of the fact of the set.</param>
/// <param name="Blocks">When it makes a job wait.</param>
internal sealed record MatchSchema(
    InputSchema Set,
    IReadOnlyList<SourceCondition> Conditions,
    IReadOnlyList<SourceNullCondition> NullChecks,
    FactsMatchBlocks Blocks);

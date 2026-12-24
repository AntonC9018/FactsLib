using FactsLib.Native;

namespace FactsLib;

/// <summary>Says when a match makes a job wait.</summary>
[CodingRules.ConfigurationBuilder]
public sealed class MatchBuilder
{
    private FactsMatchBlocks _blocks = FactsMatchBlocks.Never;

    private MatchBuilder()
    {
    }

    internal static FactsMatchBlocks Read(Action<MatchBuilder>? configure)
    {
        var builder = new MatchBuilder();
        configure?.Invoke(builder);
        return builder._blocks;
    }

    /// <summary>
    /// Makes a job wait while a fact of the earlier set has no match among the facts that the job gets. A fact with a
    /// null in one of the compared properties does not count.
    /// </summary>
    public void BlockedIfUnmatched()
    {
        // The other condition includes this one.
        if (_blocks == FactsMatchBlocks.Never)
        {
            _blocks = FactsMatchBlocks.IfUnmatched;
        }
    }

    /// <summary>The same, but the job also waits while one of the compared properties is null.</summary>
    public void BlockedIfNullOrUnmatched()
    {
        _blocks = FactsMatchBlocks.IfNullOrUnmatched;
    }
}

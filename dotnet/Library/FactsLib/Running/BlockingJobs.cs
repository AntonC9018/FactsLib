using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// The unfinished jobs for which another job waits. Combine them with <c>|</c>. A job is unfinished if it is stale or
/// potentially affected.
/// </summary>
/// <remarks>
/// All but <see cref="OfCurrentFacts" /> are about jobs that could add a fact of a kind that is searched, or a fact
/// from which a job makes one. It does not matter whether the lookup would find that fact.
/// </remarks>
public readonly record struct BlockingJobs
{
    internal BlockingJobs(FactsBlockingJobs flags)
    {
        Flags = flags;
    }

    internal FactsBlockingJobs Flags { get; }

    /// <summary>None. A job can still be blocked by what its rule declares.</summary>
    public static BlockingJobs None => default;

    /// <summary>Those that output what the job would read now, also if they failed or lack a fact.</summary>
    public static BlockingJobs OfCurrentFacts { get; } = new(FactsBlockingJobs.OfCurrentFacts);

    /// <summary>Those that can still run, now or after others.</summary>
    public static BlockingJobs CanAddFacts { get; } = new(FactsBlockingJobs.CanAddFacts);

    /// <summary>Those that failed, and those that wait for one that did.</summary>
    public static BlockingJobs Failed { get; } = new(FactsBlockingJobs.Failed);

    /// <summary>Those whose rule needs a fact that is missing, and those that wait for one of them.</summary>
    public static BlockingJobs MissingFact { get; } = new(FactsBlockingJobs.MissingFact);

    /// <summary>Joins them. A job waits for any of them.</summary>
    public static BlockingJobs operator |(BlockingJobs left, BlockingJobs right) => new(left.Flags | right.Flags);

    /// <inheritdoc />
    public override string ToString() => Flags.ToString();
}

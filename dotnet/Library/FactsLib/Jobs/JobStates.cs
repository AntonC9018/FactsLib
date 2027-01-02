using FactsLib.Native;

namespace FactsLib;

/// <summary>The states of a job, which can be in several at once. Combine them with <c>|</c>.</summary>
public readonly record struct JobStates
{
    internal JobStates(FactsJobStates flags)
    {
        Flags = flags;
    }

    internal FactsJobStates Flags { get; }

    /// <summary>The job need not run, and neither must any that it depends on.</summary>
    public static JobStates UpToDate { get; } = new(FactsJobStates.UpToDate);

    /// <summary>The job need not run, but one that it depends on must or may.</summary>
    public static JobStates PotentiallyAffected { get; } = new(FactsJobStates.PotentiallyAffected);

    /// <summary>The job must run. It can be blocked or have failed too.</summary>
    public static JobStates Stale { get; } = new(FactsJobStates.Stale);

    /// <summary>The job must run because its latest attempt failed, and nothing that it depends on changed since.</summary>
    public static JobStates Failed { get; } = new(FactsJobStates.Failed);

    /// <summary>The job must run, but a fact that it needs does not exist.</summary>
    public static JobStates BlockedByMissingFact { get; } = new(FactsJobStates.BlockedByMissingFact);

    /// <summary>
    /// The job must run, but one above it must or may run first. It outputs what this job would read, or might add a
    /// fact for which the rule waits because of <c>BlockedBy</c> in its declaration.
    /// </summary>
    public static JobStates BlockedByJobAbove { get; } = new(FactsJobStates.BlockedByJobAbove);

    /// <summary><see cref="BlockedByMissingFact" /> or <see cref="BlockedByJobAbove" />.</summary>
    public static JobStates Blocked { get; } = BlockedByMissingFact | BlockedByJobAbove;

    /// <inheritdoc cref="UpToDate" path="/summary" />
    public bool IsUpToDate => HasAny(FactsJobStates.UpToDate);

    /// <inheritdoc cref="PotentiallyAffected" path="/summary" />
    public bool IsPotentiallyAffected => HasAny(FactsJobStates.PotentiallyAffected);

    /// <inheritdoc cref="Stale" path="/summary" />
    public bool IsStale => HasAny(FactsJobStates.Stale);

    /// <inheritdoc cref="Failed" path="/summary" />
    public bool IsFailed => HasAny(FactsJobStates.Failed);

    /// <summary>The job is blocked, for one reason or both.</summary>
    public bool IsBlocked => HasAny(Blocked.Flags);

    /// <inheritdoc cref="BlockedByMissingFact" path="/summary" />
    public bool IsBlockedByMissingFact => HasAny(FactsJobStates.BlockedByMissingFact);

    /// <inheritdoc cref="BlockedByJobAbove" path="/summary" />
    public bool IsBlockedByJobAbove => HasAny(FactsJobStates.BlockedByJobAbove);

    /// <summary>Joins states. A query for them finds the jobs in any of them.</summary>
    public static JobStates operator |(JobStates left, JobStates right) => new(left.Flags | right.Flags);

    private bool HasAny(FactsJobStates flags) => (Flags & flags) != 0;

    /// <inheritdoc />
    public override string ToString() => Flags.ToString();
}

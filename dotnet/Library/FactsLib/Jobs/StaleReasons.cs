using FactsLib.Native;

namespace FactsLib;

/// <summary>Why a job must run, or why an attempt ran. There can be several reasons.</summary>
public readonly record struct StaleReasons
{
    private readonly FactsStaleReasons _flags;

    internal StaleReasons(FactsStaleReasons flags)
    {
        _flags = flags;
    }

    /// <summary>The job never ran.</summary>
    public bool NeverRan => Has(FactsStaleReasons.NeverRan);

    /// <summary>A fact that it reads changed, appeared or is gone, or a lookup finds another one.</summary>
    public bool InputsChanged => Has(FactsStaleReasons.InputsChanged);

    /// <summary>The rule has another implementation version than when the job ran.</summary>
    public bool ImplementationVersionChanged => Has(FactsStaleReasons.ImplementationVersionChanged);

    /// <summary>The latest attempt failed, was rejected or was stopped, or it still runs.</summary>
    public bool LatestAttemptNotAccepted => Has(FactsStaleReasons.LatestAttemptNotAccepted);

    /// <summary>
    /// The host asked for it with <see cref="ChangeSet.RequestRerun(IRule, string?)" />, and no result was accepted since.
    /// </summary>
    public bool RerunRequested => Has(FactsStaleReasons.RerunRequested);

    private bool Has(FactsStaleReasons flag) => (_flags & flag) != 0;

    /// <inheritdoc />
    public override string ToString() => _flags.ToString();
}

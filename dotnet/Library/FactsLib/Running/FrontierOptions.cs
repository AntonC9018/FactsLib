using FactsLib.Native;

namespace FactsLib;

/// <summary>Says which jobs of a rule a frontier has.</summary>
public sealed class FrontierOptions
{
    /// <summary>
    /// Leaves out the jobs outside it, also from the counts. They can still block those in it. By default, all jobs are
    /// in the frontier.
    /// </summary>
    public Closure? Closure { get; init; }

    /// <summary>
    /// Which unfinished jobs to wait for, besides those that the lookups of the rule declare. By default, only for those
    /// whose facts a job would read now.
    /// </summary>
    public BlockingJobs BlockedBy { get; init; } = BlockingJobs.OfCurrentFacts;

    /// <summary>Which failed jobs to leave out. By default, those that this run tried already.</summary>
    public FailedJobs FailedJobs { get; init; }

    /// <summary>Opens a frontier of a rule in the engine.</summary>
    internal unsafe FrontierHandle Open(
        RunHandle run,
        RuleSchema rule,
        FactsEngine engine,
        CancellationToken ct,
        out JobCounts atStart)
    {
        using var cancel = NativeCancelScope.Create(ct);
        var stop = cancel.Handle;
        FrontierHandle? frontier = null;
        NativeJobCounts counts = default;
        var code = Closure is null
            ? OpenWith(closure: null, out var error)
            : Closure.Use(engine, OpenWith, out error);
        NativeCall.ThrowIfError(code, in error, ct);
        atStart = new JobCounts(in counts);
        return frontier!;

        FactsErrorCode OpenWith(NativeClosure* closure, out NativeError openError)
        {
            var options = new NativeFrontierOptions
            {
                Closure = closure,
                BlockedBy = BlockedBy.Flags,
                FailedJobs = (FactsFailedJobs) FailedJobs,
            };
            return NativeMethods.FrontierOpen(
                run,
                rule.NativeId,
                in options,
                stop,
                out frontier,
                out counts,
                out openError);
        }
    }
}

/// <summary>
/// Which failed jobs a run leaves out. A job has failed if its latest attempt did, and nothing that it depends on
/// changed since. Once something does, it runs again in any case.
/// </summary>
public enum FailedJobs
{
    /// <summary>Those that were tried in this run, so a run tries each once. It retries those of earlier runs.</summary>
    ExcludeFailedInRun = 0,

    /// <summary>Those of earlier runs too, for example while an online service does not work.</summary>
    ExcludeAllFailed = 1,

    /// <summary>None, so that a run tries a job again each time it goes through its rule.</summary>
    Include = 2,
}

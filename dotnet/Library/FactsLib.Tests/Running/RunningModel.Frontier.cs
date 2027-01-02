using FactsLib.Native;

namespace FactsLib.Tests;

/// <summary>Which jobs a pass runs.</summary>
internal sealed partial class RunningModel
{
    /// <summary>What made a difference in some frontier, so that the test can say that the model was asked enough.</summary>
    internal HashSet<string> Differences { get; } = [];

    /// <summary>What the passes said about how far they are.</summary>
    internal List<ModelReport> Reports { get; } = [];

    internal static string NameFact(string scan) => $"{nameof(Scan)} {scan}";

    internal static string NameFact<TFact>(PageKey page) => $"{typeof(TFact).Name} {page}";

    private List<ModelJob> OpenFrontier(ModelPass pass, string rule, List<ModelJob> jobs, out ModelCounts counts)
    {
        var inClosure = jobs;
        if (pass.Closure is { } closure)
        {
            var upstream = closure.IsDownstream ? null : FindUpstream(closure.StartFacts);
            inClosure = jobs.FindAll(
                job => upstream?.Contains(job.Name) ?? IsDownstream(job, closure.StartFacts));
            if (inClosure is not [] && inClosure.Count < jobs.Count)
            {
                Differences.Add($"{rule} {(closure.IsDownstream ? "downstream" : "upstream")}");
            }
        }

        counts = default;
        var toRun = new List<ModelJob>();
        foreach (var job in inClosure)
        {
            if (!IsStale(job))
            {
                counts.NotStale++;
            }
            else if (IsLeftOut(job, pass))
            {
                counts.FailedBefore++;
            }
            else if (job.FindMissing() is not [] || MustWait(job, pass.BlockedBy))
            {
                counts.Blocked++;
            }
            else
            {
                counts.SeveralFound += job.FindSeveral() is [] ? 0 : 1;
                counts.ToRun += job.FindSeveral() is [] ? 1 : 0;
                toRun.Add(job);
            }
        }
        return toRun;
    }

    private bool HasFailed(ModelJob job) => FindSameTry(job)?.Ending == SavedEnding.Failed;

    private bool IsLeftOut(ModelJob job, ModelPass pass)
    {
        var tried = FindSameTry(job);
        var wasTried = tried?.Run == pass.Run && tried.Ending != SavedEnding.Accepted;
        var isLeftOut = pass.FailedJobs switch
        {
            FailedJobs.ExcludeFailedInRun => wasTried,
            FailedJobs.ExcludeAllFailed => wasTried || HasFailed(job),
            FailedJobs.Include => false,
            _ => throw new InvalidOperationException("Unknown value."),
        };
        if (isLeftOut != wasTried)
        {
            Differences.Add($"{pass.FailedJobs}");
        }
        return isLeftOut;
    }

    private bool MustWait(ModelJob job, BlockingJobs blockedBy)
    {
        var flags = blockedBy.Flags;
        var isBelowUnsettled = FindUnsettledAbove(job) is not [];
        if (isBelowUnsettled && flags.HasFlag(FactsBlockingJobs.OfCurrentFacts))
        {
            return true;
        }
        if (isBelowUnsettled)
        {
            Differences.Add("not OfCurrentFacts");
        }
        if (!job.HasLookups)
        {
            return false;
        }
        // Each rule with lookups searches for both pages and classifications.
        var blocking = FactsBlockingJobs.None;
        foreach (var unsettled in SplitJobs.Concat(ClassifyJobs).Where(IsUnsettled))
        {
            blocking |= FindWhatItBlocksAs(unsettled);
        }
        blocking &= flags;
        if (blocking == FactsBlockingJobs.None)
        {
            return false;
        }
        Differences.Add($"{blocking}");
        return true;
    }

    /// <summary>A job that cannot run until something changes does not count as one that can add facts.</summary>
    private FactsBlockingJobs FindWhatItBlocksAs(ModelJob unsettled)
    {
        var stuck = FactsBlockingJobs.None;
        if (HasFailed(unsettled) || FindUnsettledAbove(unsettled).Exists(IsStuckAtFailed))
        {
            stuck |= FactsBlockingJobs.Failed;
        }
        return stuck == FactsBlockingJobs.None ? FactsBlockingJobs.CanAddFacts : stuck;

        // Jobs that other jobs are below never lack a fact here.
        bool IsStuckAtFailed(ModelJob above) => FindWhatItBlocksAs(above) == FactsBlockingJobs.Failed;
    }

    /// <summary>
    /// Whether something that the job would read now, or that its latest attempt read, is one of the facts or was
    /// made from one.
    /// </summary>
    private bool IsDownstream(ModelJob job, List<string> facts)
    {
        var readNow = job.FindRead();
        var readBefore = (_latest.GetValueOrDefault(job.Name)?.Read ?? [])
            .Except(readNow);
        var isReachedNow = readNow.Concat(job.FindSeveral())
            .Any(read => IsReached(read) || IsOfReachedJob(read));
        return isReachedNow || readBefore.Any(WasReached);

        bool IsReached(ModelRead read) => facts.Contains(read.Fact);

        bool IsOfReachedJob(ModelRead read)
        {
            var maker = read.MadeBy is null ? null : FindJob(read.MadeBy.Job);
            return maker is not null && IsDownstream(maker, facts);
        }

        // Its job can read something else by now, or not exist anymore.
        bool WasReached(ModelRead read)
        {
            var isReachedNow = IsReached(read) || IsOfReachedJob(read);
            var readByMaker = read.MadeBy?.Read ?? [];
            return isReachedNow || readByMaker.Exists(WasReached);
        }
    }

    /// <summary>Returns the jobs that output the facts, and those that output what these read, now or before.</summary>
    private HashSet<string> FindUpstream(List<string> facts)
    {
        var found = new HashSet<string>();
        foreach (var fact in facts)
        {
            Add(FindCurrentMaker(fact));
        }
        return found;

        void Add(ModelTry? maker)
        {
            if (maker is null)
            {
                return;
            }
            var read = maker.Read;
            if (FindJob(maker.Job) is { } job)
            {
                if (!found.Add(maker.Job))
                {
                    return;
                }
                read = [.. job.FindRead(), .. job.FindSeveral(), .. _latest[maker.Job].Read];
            }
            foreach (var version in read)
            {
                Add(version.MadeBy);
            }
        }
    }

    private ModelTry? FindCurrentMaker(string fact)
    {
        return FindIn(_pages) ?? FindIn(_classifications) ?? FindIn(_reviews) ?? FindIn(_gatherings);

        ModelTry? FindIn<TFact>(ModelKind<PageKey, TFact> kind) where TFact : class
        {
            return kind.Current
                .Where(current => NameFact<TFact>(current.Key) == fact)
                .Select(current => kind.FindMaker(current.Key))
                .FirstOrDefault();
        }
    }

    /// <summary>Returns null if its anchor fact is not current.</summary>
    private ModelJob? FindJob(string name)
    {
        return SplitJobs.Concat(ClassifyJobs)
            .Concat(ReviewJobs)
            .Concat(GatherJobs)
            .FirstOrDefault(job => job.Name == name);
    }
}

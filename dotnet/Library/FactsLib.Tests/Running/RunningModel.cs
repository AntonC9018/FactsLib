using FactsLib.Native;

namespace FactsLib.Tests;

/// <summary>What the function of a rule does with a job.</summary>
internal enum JobAction
{
    Complete,

    /// <summary>Change a fact that the job read, then complete. Not for "classify" and "gather", which then only complete.</summary>
    /// <remarks>What "gather" reads is also read by other jobs of its run, which the model does not follow.</remarks>
    ChangeAndComplete,

    Fail,
    ReportNothing,

    /// <summary>Throw out of the function, which stops the pass.</summary>
    Throw,

    /// <summary>End the process. Not even the finished jobs of the chunk are saved.</summary>
    Crash,
}

/// <summary>How a pass over the rules ended.</summary>
internal enum PassEnding
{
    ReachedEnd,
    Threw,
    Crashed,
}

/// <summary>What one pass over the rules is given.</summary>
internal sealed record ModelPass
{
    public required int Run { get; init; }
    public required int SplitChunkSize { get; init; }
    public required int ClassifyChunkSize { get; init; }
    public required int ReviewChunkSize { get; init; }
    public required int GatherChunkSize { get; init; }
    public required bool WithoutClassify { get; init; }
    public required ModelClosure? Closure { get; init; }
    public required BlockingJobs BlockedBy { get; init; }
    public required FailedJobs FailedJobs { get; init; }
    public required Func<string, JobAction> ChooseAction { get; init; }
}

/// <summary>
/// Says what running <see cref="ReviewRules" /> should do, in the simplest way that is right. The pages of a scan
/// are named after the first letter of its path, so scans with the same first letter output the same facts.
/// </summary>
internal sealed partial class RunningModel
{
    /// <summary>What a job of <see cref="JobAction.Fail" /> says.</summary>
    internal const string FailureText = "broken";

    private const int SplitVersion = 1;
    private const int ReviewVersion = 1;
    private const int GatherVersion = 1;

    private readonly List<ModelScan> _scans = [];
    private readonly ModelKind<PageKey, ScanPage> _pages;
    private readonly ModelKind<PageKey, Classification> _classifications;
    private readonly ModelKind<PageKey, Review> _reviews;
    private readonly ModelKind<PageKey, Gathering> _gatherings;

    /// <summary>The latest attempt of each job, by its name.</summary>
    private readonly Dictionary<string, ModelTry> _latest = [];

    /// <summary>The names of the jobs that were asked to run again and have no accepted result since.</summary>
    private readonly HashSet<string> _toRerun = [];

    private int _saveCount;

    internal RunningModel()
    {
        _pages = new ModelKind<PageKey, ScanPage>(
            job => _scans.Find(scan => scan.Value is not null && NameOfSplit(scan.Path) == job)
                ?.Joined);
        _classifications = new ModelKind<PageKey, Classification>(job => FindPlace(job, NameOf));
        _reviews = new ModelKind<PageKey, Review>(job => FindPlace(job, NameOfReview));
        _gatherings = new ModelKind<PageKey, Gathering>(job => FindPlace(job, NameOfGather));

        int? FindPlace(string job, Func<PageKey, string> getName)
        {
            return _pages.Current
                .Where(page => getName(page.Key) == job)
                .Select(page => _pages.FindPlace(page.Key))
                .FirstOrDefault();
        }
    }

    /// <summary>The names of the jobs whose code ran, in order.</summary>
    internal List<string> Ran { get; } = [];

    /// <summary>The attempts of all runs, in order.</summary>
    internal List<ModelAttempt> Attempts { get; } = [];

    /// <summary>How each run ended, in order, or null if it did not end yet.</summary>
    internal List<SavedRunEnding?> Runs { get; } = [];

    internal int ClassifyVersion { get; set; } = 1;

    internal ModelKind<PageKey, ScanPage> Pages => _pages;

    internal ModelKind<PageKey, Classification> Classifications => _classifications;

    internal ModelKind<PageKey, Review> Reviews => _reviews;

    internal ModelKind<PageKey, Gathering> Gatherings => _gatherings;

    private IEnumerable<ModelJob> SplitJobs
    {
        get
        {
            return _scans.Where(static scan => scan.Value is not null)
                .Select(NewSplitJob);
        }
    }

    private IEnumerable<ModelJob> ClassifyJobs => _pages.Current.Select(page => NewClassifyJob(page.Value));

    private IEnumerable<ModelJob> ReviewJobs => _pages.Current.Select(page => NewReviewJob(page.Value));

    private IEnumerable<ModelJob> GatherJobs => _pages.Current.Select(page => NewGatherJob(page.Value));

    /// <summary>What a query says of each job.</summary>
    internal IEnumerable<ModelJobStatus> JobStatuses
    {
        get
        {
            return SplitJobs.Concat(ClassifyJobs)
                .Concat(ReviewJobs)
                .Concat(GatherJobs)
                .Select(NewStatus);
        }
    }

    internal static string NameOf(Scan scan) => NameOfSplit(scan.Path);

    private static string NameOfSplit(string path) => $"split({path})";

    internal static string NameOf(PageKey page) => $"classify({page.Pdf}, {page.Number})";

    internal static string NameOfReview(PageKey page) => $"review({page.Pdf}, {page.Number})";

    internal static string NameOfGather(PageKey page) => $"gather({page.Pdf}, {page.Number})";

    /// <summary>Changes what "review" depends on, and searches with.</summary>
    internal static Classification ChangeClassification(Classification classification)
    {
        return classification with
        {
            Name = classification.Name is null ? "typed" : null,
        };
    }

    /// <summary>Changes what "split" depends on every other time.</summary>
    internal static Scan ChangeScan(Scan scan)
    {
        if (scan.Scanner is null)
        {
            return new Scan(Path: scan.Path, scan.PageCount, Scanner: "Canon");
        }
        var otherCount = (scan.PageCount + 1) % 4;
        return new Scan(Path: scan.Path, otherCount);
    }

    /// <summary>Scans of one page output the same text, so that some collisions have equal values.</summary>
    internal static ScanPage[] SplitScan(Scan scan)
    {
        var pages = new ScanPage[scan.PageCount];
        for (var i = 0; i < pages.Length; i++)
        {
            var key = new PageKey(scan.Path[..1], Number: i + 1);
            var text = pages.Length == 1 ? "single page" : $"{scan.Path}, {scan.PageCount} pages";
            pages[i] = new ScanPage(key, text);
        }
        return pages;
    }

    internal static Classification ClassifyPage(ScanPage page) =>
        new(page.Key, DocType.Other, Name: page.Text, Count: null);

    internal void Record(Scan scan)
    {
        _saveCount++;
        var saved = _scans.Find(other => other.Path == scan.Path);
        if (saved is null)
        {
            saved = new ModelScan(scan.Path);
            _scans.Add(saved);
        }
        if (saved.Value is null)
        {
            saved.Joined = _saveCount;
        }
        saved.Value = scan;
    }

    /// <summary>Does nothing if the scan was never recorded.</summary>
    internal void Retract(string path)
    {
        if (_scans.Find(scan => scan.Path == path) is { } saved)
        {
            saved.Value = null;
        }
    }

    /// <param name="key">The page.</param>
    /// <param name="page">Null retracts it.</param>
    internal ChangeCounts EnterPage(PageKey key, ScanPage? page)
    {
        _saveCount++;
        return _pages.Enter(key, page, _saveCount);
    }

    /// <param name="key">The page of the classification.</param>
    /// <param name="value">Null retracts it.</param>
    internal ChangeCounts EnterClassification(PageKey key, Classification? value)
    {
        _saveCount++;
        return _classifications.Enter(key, value, _saveCount);
    }

    /// <summary>Returns whether the job exists.</summary>
    internal bool RequestSplit(string path)
    {
        if (!_scans.Exists(scan => scan.Path == path && scan.Value is not null))
        {
            return false;
        }
        RequestRerun(NameOfSplit(path));
        return true;
    }

    /// <inheritdoc cref="RequestSplit" />
    internal bool RequestClassify(PageKey page)
    {
        if (_pages.FindCurrent(page) is null)
        {
            return false;
        }
        RequestRerun(NameOf(page));
        return true;
    }

    private void RequestRerun(string job)
    {
        _toRerun.Add(job);
        if (_latest.GetValueOrDefault(job) is { } latest)
        {
            latest.IsRerunRequested = true;
        }
    }

    /// <summary>Starts a run. If the process of the last one died, that one is now interrupted.</summary>
    internal void StartRun()
    {
        if (Runs is [.., null])
        {
            Runs[^1] = SavedRunEnding.Interrupted;
        }
        Runs.Add(null);
        for (var i = 0; i < Attempts.Count; i++)
        {
            Attempts[i] = Attempts[i] with
            {
                Ending = Attempts[i].Ending ?? SavedEnding.Interrupted,
            };
        }
    }

    internal void FinishRun() => Runs[^1] = SavedRunEnding.Finished;

    internal PassEnding Execute(ModelPass pass)
    {
        var ruleCount = pass.WithoutClassify ? 3 : 4;
        var reporter = new ModelReporter(Reports, ruleCount);
        var splitDone = ExecuteRule(pass, reporter, "split", SplitJobs, chunkSize: pass.SplitChunkSize);
        if (splitDone != PassEnding.ReachedEnd)
        {
            return splitDone;
        }

        if (!pass.WithoutClassify)
        {
            var classifyDone = ExecuteRule(
                pass,
                reporter,
                "classify",
                ClassifyJobs,
                chunkSize: pass.ClassifyChunkSize);
            if (classifyDone != PassEnding.ReachedEnd)
            {
                return classifyDone;
            }
        }

        var reviewDone = ExecuteRule(pass, reporter, "review", ReviewJobs, chunkSize: pass.ReviewChunkSize);
        if (reviewDone != PassEnding.ReachedEnd)
        {
            return reviewDone;
        }
        return ExecuteRule(pass, reporter, "gather", GatherJobs, chunkSize: pass.GatherChunkSize);
    }

    private ModelJob NewSplitJob(ModelScan scan)
    {
        var name = NameOfSplit(scan.Path);
        return new ModelJob(
            Name: name,
            Rule: "split",
            SplitVersion,
            Observe: () => scan.Value!.PageCount,
            FindRead: () => [new ModelRead(NameFact(scan.Path), MadeBy: null)],
            Change: Change,
            Save: Save);

        void Change()
        {
            var changed = ChangeScan(scan.Value!);
            scan.Value = changed;
        }

        void Save(ModelTry attempt, int save)
        {
            var pages = new Dictionary<PageKey, ScanPage>();
            foreach (var page in SplitScan(scan.Value!))
            {
                pages.Add(page.Key, page);
            }
            _pages.SetOutputs(attempt, pages, save);
        }
    }

    private ModelJob NewClassifyJob(ScanPage page)
    {
        var name = NameOf(page.Key);
        return new ModelJob(
            Name: name,
            Rule: "classify",
            ClassifyVersion,
            Observe: () => page,
            FindRead: () => [ReadPage(page)],
            Change: static () => { },
            Save: Save);

        void Save(ModelTry attempt, int save)
        {
            var classifications = new Dictionary<PageKey, Classification>
            {
                [page.Key] = ClassifyPage(page),
            };
            _classifications.SetOutputs(attempt, classifications, save);
        }
    }

    private ModelJob NewReviewJob(ScanPage page)
    {
        var name = NameOfReview(page.Key);
        return new ModelJob(
            Name: name,
            Rule: "review",
            ReviewVersion,
            Observe: Observe,
            FindRead: FindRead,
            Change: Change,
            Save: Save)
        {
            FindSeveral = FindSeveral,
            FindMissing = FindMissing,
            HasLookups = true,
        };

        List<string> FindMissing() => _classifications.FindCurrent(page.Key) is null ? ["Classification"] : [];

        List<ModelRead> FindRead()
        {
            var read = new List<ModelRead> { ReadPage(page), ReadPage(FindLast(page.Key)) };
            if (_classifications.FindCurrent(page.Key) is { } classification)
            {
                read.Add(ReadClassification(classification));
            }
            if (FindTwins(page.Key) is [var twin])
            {
                read.Add(ReadPage(twin));
            }
            return read;
        }

        List<ModelRead> FindSeveral()
        {
            var twins = FindTwins(page.Key);
            if (twins.Count < 2)
            {
                return [];
            }
            return twins.ConvertAll(ReadPage);
        }

        // The type of the classification is declared, and its name is what the next lookup searches with.
        object Observe()
        {
            var classification = _classifications.FindCurrent(page.Key);
            var twins = FindTwins(page.Key);
            object? twin = twins.Count > 1 ? "several" : twins.SingleOrDefault();
            var last = FindLast(page.Key);
            return new ObservedReview(page, classification?.Type, classification?.Name, twin, last.Key);
        }

        void Change()
        {
            var classification = _classifications.FindCurrent(page.Key);
            var changed = ChangeClassification(classification!);
            EnterClassification(page.Key, changed);
        }

        void Save(ModelTry attempt, int save)
        {
            var twin = FindTwins(page.Key)
                .SingleOrDefault();
            var reviews = new Dictionary<PageKey, Review>
            {
                [page.Key] = new(page.Key, LastNumber: FindLast(page.Key).Key.Number, Twin: twin?.Key.ToString()),
            };
            _reviews.SetOutputs(attempt, reviews, save);
        }
    }

    private ModelJob NewGatherJob(ScanPage anchor)
    {
        var page = anchor.Key;
        var name = NameOfGather(page);
        return new ModelJob(
            Name: name,
            Rule: "gather",
            GatherVersion,
            Observe: () => FindGathered(page).Observe(),
            FindRead: FindRead,
            Change: static () => { },
            Save: Save)
        {
            FindMissing = () => FindGathered(page).FindMissing(),
            HasLookups = true,
        };

        List<ModelRead> FindRead()
        {
            var found = FindGathered(page);
            var pagesRead = found.Others
                .Concat(found.Named)
                .Append(anchor)
                .Select(ReadPage);
            var classificationsRead = found.Classifications
                .Concat(found.Twins)
                .Concat(found.Counted)
                .Select(ReadClassification);
            return pagesRead.Concat(classificationsRead)
                .ToList();
        }

        void Save(ModelTry attempt, int save)
        {
            var gatherings = new Dictionary<PageKey, Gathering>
            {
                [page] = FindGathered(page).ToGathering(),
            };
            _gatherings.SetOutputs(attempt, gatherings, save);
        }
    }

    private Gathered FindGathered(PageKey page)
    {
        var others = _pages.Current
            .Select(static other => other.Value)
            .Where(other => other.Key.Pdf == page.Pdf && other.Key.Number != page.Number)
            .ToList();
        var all = _classifications.Current
            .Select(static classification => classification.Value)
            .ToList();
        var classifications = all.FindAll(IsOfOther);
        var named = _pages.Current
            .Select(static other => other.Value)
            .Where(IsNamed)
            .ToList();
        var twins = all.FindAll(IsTwin);
        var counted = all.FindAll(IsCounted);
        return new Gathered(
            page,
            Others: others,
            Classifications: classifications,
            Named: named,
            Twins: twins,
            Counted: counted);

        bool IsOfOther(Classification it) => it.Type != DocType.Title && others.Exists(other => other.Key == it.Page);

        bool IsNamed(ScanPage it) => classifications.Exists(classification => classification.Name == it.Text);

        bool IsTwin(Classification it)
        {
            return classifications.Exists(
                classification => classification.Name == it.Name && classification.Page.Number != it.Page.Number);
        }

        bool IsCounted(Classification it)
        {
            return it.Count != null
                && classifications.Exists(
                    classification => classification.Page.Pdf == it.Page.Pdf && classification.Count == null);
        }
    }

    /// <summary>Returns the pages whose text is the name in the classification of a page.</summary>
    private List<ScanPage> FindTwins(PageKey page)
    {
        var name = _classifications.FindCurrent(page)
            ?.Name;
        return _pages.Current
            .Select(static other => other.Value)
            .Where(other => other.Text == name)
            .ToList();
    }

    private ScanPage FindLast(PageKey page)
    {
        return _pages.Current
            .Select(static other => other.Value)
            .Where(other => other.Key.Pdf == page.Pdf)
            .MaxBy(static other => other.Key.Number)!;
    }

    private ModelRead ReadPage(ScanPage page)
    {
        var name = NameFact<ScanPage>(page.Key);
        var maker = _pages.FindMaker(page.Key);
        return new ModelRead(name, maker);
    }

    private ModelRead ReadClassification(Classification classification)
    {
        var name = NameFact<Classification>(classification.Page);
        var maker = _classifications.FindMaker(classification.Page);
        return new ModelRead(name, maker);
    }

    /// <summary>
    /// Returns the jobs that output what a job would read now and must or may run again. A fact that a user entered
    /// waits for no job, and one that several jobs output waits only for the one whose version counts.
    /// </summary>
    private List<string> FindJobsAbove(ModelJob job)
    {
        return FindUnsettledAbove(job)
            .Select(static above => above.Name)
            .ToList();
    }

    private List<ModelJob> FindUnsettledAbove(ModelJob job)
    {
        var makers = job.FindRead()
            .Concat(job.FindSeveral())
            .Select(static read => read.MadeBy?.Job)
            .ToHashSet();
        return SplitJobs.Concat(ClassifyJobs)
            .Where(other => makers.Contains(other.Name) && IsUnsettled(other))
            .ToList();
    }

    private bool IsUnsettled(ModelJob job) => IsStale(job) || FindUnsettledAbove(job) is not [];

    private bool IsStale(ModelJob job) => FindReasons(job) != default || job.FindMissing() is not [];

    private StaleReasons FindReasons(ModelJob job)
    {
        var reasons = FactsStaleReasons.None;
        if (_toRerun.Contains(job.Name))
        {
            reasons |= FactsStaleReasons.RerunRequested;
        }
        if (_latest.GetValueOrDefault(job.Name) is not { } latest)
        {
            return new StaleReasons(reasons | FactsStaleReasons.NeverRan);
        }
        var current = job.Observe();
        if (!latest.Observed.Equals(current))
        {
            reasons |= FactsStaleReasons.InputsChanged;
        }
        if (latest.RuleVersion != job.Version)
        {
            reasons |= FactsStaleReasons.ImplementationVersionChanged;
        }
        if (latest.Ending != SavedEnding.Accepted)
        {
            reasons |= FactsStaleReasons.LatestAttemptNotAccepted;
        }
        return new StaleReasons(reasons);
    }

    private ModelJobStatus NewStatus(ModelJob job)
    {
        var states = FindStates(job);
        var reasons = FindReasons(job);
        return new ModelJobStatus(
            job.Name,
            states,
            reasons,
            MissingInputs: job.FindMissing(),
            JobsAbove: FindJobsAbove(job));
    }

    private JobStates FindStates(ModelJob job)
    {
        var isBelowUnsettled = FindJobsAbove(job) is not [];
        if (!IsStale(job) && isBelowUnsettled)
        {
            return JobStates.PotentiallyAffected;
        }
        if (!IsStale(job))
        {
            return JobStates.UpToDate;
        }
        var states = JobStates.Stale;
        if (HasFailed(job))
        {
            states |= JobStates.Failed;
        }
        if (job.FindMissing() is not [])
        {
            states |= JobStates.BlockedByMissingFact;
        }
        if (isBelowUnsettled)
        {
            states |= JobStates.BlockedByJobAbove;
        }
        return states;
    }

    /// <summary>Returns the latest try if nothing that the job depends on changed since.</summary>
    private ModelTry? FindSameTry(ModelJob job)
    {
        var latest = _latest.GetValueOrDefault(job.Name);
        var reasons = FindReasons(job);
        var isChanged = reasons.InputsChanged || reasons.ImplementationVersionChanged;
        if (isChanged || latest is { IsRerunRequested: true })
        {
            return null;
        }
        return latest;
    }

    private PassEnding ExecuteRule(
        ModelPass pass,
        ModelReporter reporter,
        string rule,
        IEnumerable<ModelJob> jobs,
        int chunkSize)
    {
        var toRun = OpenFrontier(pass, rule, jobs.ToList(), out var counts);
        reporter.StartRule(rule, counts);
        foreach (var chunk in toRun.Chunk(chunkSize))
        {
            var jobCount = chunk.Count(static job => job.FindSeveral() is []);
            if (jobCount > 0)
            {
                reporter.StartChunk(jobCount);
            }
            var firstAttempt = Attempts.Count;
            var actions = chunk
                .Where(static job => job.FindSeveral() is [])
                .Select(job => pass.ChooseAction(job.Name));
            var ending = FindEnding(actions);
            ExecuteChunk(pass, chunk, ending);
            if (ending != PassEnding.ReachedEnd)
            {
                return ending;
            }
            if (jobCount > 0)
            {
                reporter.FinishChunk(Attempts.Skip(firstAttempt));
            }
        }
        reporter.FinishRule();
        return PassEnding.ReachedEnd;
    }

    private void ExecuteChunk(ModelPass pass, ModelJob[] chunk, PassEnding ending)
    {
        // The results of the chunk are saved together.
        _saveCount++;
        var stopped = false;
        foreach (var job in chunk)
        {
            var observed = job.Observe();
            var read = job.FindRead();
            var reasons = FindReasons(job);
            var started = new ModelAttempt(
                Run: pass.Run,
                Rule: job.Rule,
                Job: job.Name,
                Version: job.Version,
                reasons,
                Ending: null,
                Failure: null);
            var attempt = EndSilently(started, ending);
            if (job.FindSeveral() is not [])
            {
                // The code of the rule does not see it.
                attempt = Fail(started, SavedFailure.SeveralFound);
            }
            else if (!stopped)
            {
                Ran.Add(job.Name);
                var action = pass.ChooseAction(job.Name);
                stopped = action is JobAction.Throw or JobAction.Crash;
                if (action == JobAction.ChangeAndComplete)
                {
                    job.Change();
                }
                if (ending != PassEnding.Crashed)
                {
                    var isChanged = !job.Observe().Equals(observed);
                    attempt = Report(started, action, isChanged: isChanged) ?? attempt;
                }
            }
            Attempts.Add(attempt);
            var tried = new ModelTry(
                job.Name,
                Run: pass.Run,
                RuleVersion: job.Version,
                observed,
                read,
                attempt.Ending);
            _latest[job.Name] = tried;
            if (attempt.Ending == SavedEnding.Accepted)
            {
                _toRerun.Remove(job.Name);
                job.Save(tried, _saveCount);
            }
        }
    }

    /// <summary>The first job that stops the pass decides how.</summary>
    private static PassEnding FindEnding(IEnumerable<JobAction> actions)
    {
        foreach (var action in actions)
        {
            if (action == JobAction.Throw)
            {
                return PassEnding.Threw;
            }
            if (action == JobAction.Crash)
            {
                return PassEnding.Crashed;
            }
        }
        return PassEnding.ReachedEnd;
    }

    /// <summary>Ends the attempt of a job that reports nothing.</summary>
    private static ModelAttempt EndSilently(ModelAttempt started, PassEnding ending)
    {
        return ending switch
        {
            PassEnding.ReachedEnd => Fail(started, SavedFailure.NoResult),
            PassEnding.Threw => End(started, SavedEnding.Cancelled),
            PassEnding.Crashed => started,
            _ => throw new InvalidOperationException("Unknown ending."),
        };
    }

    /// <summary>Returns null if the job reports nothing.</summary>
    private static ModelAttempt? Report(ModelAttempt started, JobAction action, bool isChanged)
    {
        return action switch
        {
            JobAction.Complete or JobAction.ChangeAndComplete when isChanged => End(started, SavedEnding.Rejected),
            JobAction.Complete or JobAction.ChangeAndComplete => End(started, SavedEnding.Accepted),
            JobAction.Fail => Fail(started, SavedFailure.Host),
            JobAction.ReportNothing or JobAction.Throw or JobAction.Crash => null,
            _ => throw new ArgumentOutOfRangeException(nameof(action)),
        };
    }

    private static ModelAttempt Fail(ModelAttempt started, SavedFailure failure)
    {
        return started with
        {
            Ending = SavedEnding.Failed,
            Failure = failure,
        };
    }

    private static ModelAttempt End(ModelAttempt started, SavedEnding ending)
    {
        return started with
        {
            Ending = ending,
        };
    }

    /// <param name="Run">The number of the run.</param>
    /// <param name="Rule">The name of the rule.</param>
    /// <param name="Job">The name of the job.</param>
    /// <param name="Version">The version of the rule that ran.</param>
    /// <param name="Reasons">Why it ran.</param>
    /// <param name="Ending">Null while it runs.</param>
    /// <param name="Failure">Why it failed, if it did.</param>
    internal sealed record ModelAttempt(
        int Run,
        string Rule,
        string Job,
        int Version,
        StaleReasons Reasons,
        SavedEnding? Ending,
        SavedFailure? Failure);

    /// <param name="Job">The name of the job.</param>
    /// <param name="States">The states that it is in.</param>
    /// <param name="Reasons">Why it must run, apart from missing facts.</param>
    /// <param name="MissingInputs">The inputs that lack something, each with the fact that was not matched, if any.</param>
    /// <param name="JobsAbove">The names of the jobs that it waits for.</param>
    internal sealed record ModelJobStatus(
        string Job,
        JobStates States,
        StaleReasons Reasons,
        List<string> MissingInputs,
        List<string> JobsAbove);

    private sealed class ModelScan(string path)
    {
        internal string Path { get; } = path;

        /// <summary>Null while the scan is retracted.</summary>
        internal Scan? Value { get; set; }

        /// <summary>The number of the save since which it is current.</summary>
        internal int Joined { get; set; }
    }

    /// <param name="Name">What identifies the job.</param>
    /// <param name="Rule">The name of the rule.</param>
    /// <param name="Version">The version of the rule.</param>
    /// <param name="Observe">Reads what the job depends on.</param>
    /// <param name="FindRead">Returns the facts that it would read now.</param>
    /// <param name="Change">What <see cref="JobAction.ChangeAndComplete" /> does.</param>
    /// <param name="Save">Saves what the job outputs, given the attempt and the number of the save.</param>
    private sealed record ModelJob(
        string Name,
        string Rule,
        int Version,
        Func<object> Observe,
        Func<List<ModelRead>> FindRead,
        Action Change,
        Action<ModelTry, int> Save)
    {
        /// <summary>Returns the facts that a lookup finds instead of one. An attempt does not save them as read.</summary>
        internal Func<List<ModelRead>> FindSeveral { get; init; } = static () => [];

        /// <summary>Returns what the job waits for, as in <see cref="ModelJobStatus.MissingInputs" />.</summary>
        internal Func<List<string>> FindMissing { get; init; } = static () => [];

        /// <summary>Whether it searches pages and classifications, so that more of them can matter.</summary>
        internal bool HasLookups { get; init; }
    }

    /// <summary>What a review depends on. The twin is null, the page, or says that there are several.</summary>
    private sealed record ObservedReview(ScanPage Page, DocType? Type, string? Name, object? Twin, PageKey Last);

    private sealed record ObservedGathering(Gathering Gathering, string NamedTexts, string TwinNames);

    /// <summary>What a job of "gather" finds.</summary>
    private sealed record Gathered(
        PageKey Page,
        List<ScanPage> Others,
        List<Classification> Classifications,
        List<ScanPage> Named,
        List<Classification> Twins,
        List<Classification> Counted)
    {
        /// <summary>Returns what the job depends on. What a match compares counts, also if the job does not read it.</summary>
        internal ObservedGathering Observe()
        {
            var namedTexts = Named.Select(static page => $"{page.Key} {page.Text}");
            var twinNames = Twins.Select(static twin => $"{twin.Page} {twin.Name}");
            return new ObservedGathering(
                ToGathering(),
                NamedTexts: string.Join(", ", namedTexts.Order(StringComparer.Ordinal)),
                TwinNames: string.Join(", ", twinNames.Order(StringComparer.Ordinal)));
        }

        internal List<string> FindMissing()
        {
            if (Others is [])
            {
                return ["Others"];
            }
            var unclassified = Others.Where(IsUnclassified)
                .Select(static other => $"Classifications for {nameof(ScanPage)} {PrintKey("Key", other.Key)}");
            var nameless = Classifications.Where(IsNameless)
                .Select(static it => $"Named for {nameof(Classification)} {PrintKey("Page", it.Page)}");
            return [.. unclassified, .. nameless];

            bool IsUnclassified(ScanPage other) => !Classifications.Exists(it => it.Page == other.Key);

            // Also if there is no name.
            bool IsNameless(Classification classification) => !Named.Exists(it => it.Text == classification.Name);

            static string PrintKey(string property, PageKey key) =>
                $"{{ {property}.Pdf = {key.Pdf}, {property}.Number = {key.Number} }}";
        }

        internal Gathering ToGathering()
        {
            return ReviewRules.NewGathering(
                Page,
                others: Others.Select(static page => page.Key),
                Classifications,
                named: Named.Select(static page => page.Key),
                twins: Twins.Select(static twin => twin.Page),
                counted: Counted.Select(static it => it.Page));
        }
    }
}

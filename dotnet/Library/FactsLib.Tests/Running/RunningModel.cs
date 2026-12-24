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
internal sealed record ModelPass(
    int Run,
    int SplitChunkSize,
    int ClassifyChunkSize,
    int ReviewChunkSize,
    int GatherChunkSize,
    bool WithoutClassify,
    Func<string, JobAction> ChooseAction);

/// <summary>
/// Says what running <see cref="ReviewRules" /> should do, in the simplest way that is right. The pages of a scan
/// are named after the first letter of its path, so scans with the same first letter output the same facts.
/// </summary>
internal sealed class RunningModel
{
    private const int SplitVersion = 1;
    private const int ReviewVersion = 1;
    private const int GatherVersion = 1;

    private readonly List<ModelScan> _scans = [];
    private readonly ModelKind<PageKey, ScanPage> _pages;
    private readonly ModelKind<PageKey, Classification> _classifications;
    private readonly ModelKind<PageKey, Review> _reviews;
    private readonly ModelKind<PageKey, Gathering> _gatherings;

    /// <summary>The latest attempt of each job, by its name. A request to run it again forgets it.</summary>
    private readonly Dictionary<string, Tried> _latest = [];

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
        _latest.Remove(NameOfSplit(path));
        return true;
    }

    /// <inheritdoc cref="RequestSplit" />
    internal bool RequestClassify(PageKey page)
    {
        if (_pages.FindCurrent(page) is null)
        {
            return false;
        }
        _latest.Remove(NameOf(page));
        return true;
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
        var splits = _scans.Where(static scan => scan.Value is not null)
            .Select(NewSplitJob)
            .Where(job => MustRun(job, pass.Run))
            .ToList();
        var splitDone = ExecuteRule(pass, splits, chunkSize: pass.SplitChunkSize);
        if (splitDone != PassEnding.ReachedEnd)
        {
            return splitDone;
        }

        if (!pass.WithoutClassify)
        {
            var classifies = _pages.Current
                .Where(page => !IsBlocked(page.Key))
                .Select(page => NewClassifyJob(page.Value))
                .Where(job => MustRun(job, pass.Run))
                .ToList();
            var classifyDone = ExecuteRule(pass, classifies, chunkSize: pass.ClassifyChunkSize);
            if (classifyDone != PassEnding.ReachedEnd)
            {
                return classifyDone;
            }
        }

        var reviews = _pages.Current
            .Where(page => !IsReviewBlocked(page.Value))
            .Select(page => NewReviewJob(page.Value))
            .Where(job => MustRun(job, pass.Run))
            .ToList();
        var reviewDone = ExecuteRule(pass, reviews, chunkSize: pass.ReviewChunkSize);
        if (reviewDone != PassEnding.ReachedEnd)
        {
            return reviewDone;
        }

        var gathers = _pages.Current
            .Where(page => !IsGatherBlocked(page.Value))
            .Select(page => NewGatherJob(page.Key))
            .Where(job => MustRun(job, pass.Run))
            .ToList();
        return ExecuteRule(pass, gathers, chunkSize: pass.GatherChunkSize);
    }

    private ModelJob NewSplitJob(ModelScan scan)
    {
        var name = NameOfSplit(scan.Path);
        return new ModelJob(
            Name: name,
            Rule: "split",
            SplitVersion,
            Observe: () => scan.Value!.PageCount,
            Change: Change,
            Save: Save);

        void Change()
        {
            var changed = ChangeScan(scan.Value!);
            scan.Value = changed;
        }

        void Save(int save)
        {
            var pages = new Dictionary<PageKey, ScanPage>();
            foreach (var page in SplitScan(scan.Value!))
            {
                pages.Add(page.Key, page);
            }
            _pages.SetOutputs(name, pages, save);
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
            Change: static () => { },
            Save: Save);

        void Save(int save)
        {
            var classifications = new Dictionary<PageKey, Classification>
            {
                [page.Key] = ClassifyPage(page),
            };
            _classifications.SetOutputs(name, classifications, save);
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
            Change: Change,
            Save: Save)
        {
            FindsSeveral = () => FindTwins(page.Key).Count > 1,
        };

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

        void Save(int save)
        {
            var twin = FindTwins(page.Key)
                .SingleOrDefault();
            var reviews = new Dictionary<PageKey, Review>
            {
                [page.Key] = new(page.Key, LastNumber: FindLast(page.Key).Key.Number, Twin: twin?.Key.ToString()),
            };
            _reviews.SetOutputs(name, reviews, save);
        }
    }

    private ModelJob NewGatherJob(PageKey page)
    {
        var name = NameOfGather(page);
        return new ModelJob(
            Name: name,
            Rule: "gather",
            GatherVersion,
            Observe: () => FindGathered(page).Observe(),
            Change: static () => { },
            Save: Save);

        void Save(int save)
        {
            var gatherings = new Dictionary<PageKey, Gathering>
            {
                [page] = FindGathered(page).ToGathering(),
            };
            _gatherings.SetOutputs(name, gatherings, save);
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

    private bool IsGatherBlocked(ScanPage page)
    {
        var found = FindGathered(page.Key);
        if (found.Others is [] || found.Classifications.Count < found.Others.Count)
        {
            return true;
        }
        if (found.Classifications.Exists(IsNameless))
        {
            return true;
        }
        var pagesRead = found.Others
            .Concat(found.Named)
            .Append(page);
        if (pagesRead.Any(read => IsBlocked(read.Key)))
        {
            return true;
        }
        var classificationsRead = found.Classifications
            .Concat(found.Twins)
            .Concat(found.Counted);
        if (classificationsRead.Any(read => IsClassificationBlocked(read.Page)))
        {
            return true;
        }
        return false;

        // Also if there is no name.
        bool IsNameless(Classification it) => !found.Named.Exists(named => named.Text == it.Name);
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

    /// <summary>A review waits for its classification, and for the jobs that make what it reads.</summary>
    private bool IsReviewBlocked(ScanPage page)
    {
        if (_classifications.FindCurrent(page.Key) is null)
        {
            return true;
        }
        if (IsClassificationBlocked(page.Key))
        {
            return true;
        }
        var last = FindLast(page.Key);
        var pagesRead = FindTwins(page.Key)
            .Append(page)
            .Append(last);
        if (pagesRead.Any(read => IsBlocked(read.Key)))
        {
            return true;
        }
        return false;
    }

    /// <summary>What a user entered waits for no job.</summary>
    private bool IsClassificationBlocked(PageKey page)
    {
        if (_classifications.FindHolder(page) is null)
        {
            return false;
        }
        var classified = _pages.FindCurrent(page)!;
        var isBlocked = IsStale(NewClassifyJob(classified));
        return isBlocked;
    }

    /// <summary>A page waits for the job whose version counts, but not for the others that output it.</summary>
    private bool IsBlocked(PageKey page)
    {
        var holder = _pages.FindHolder(page);
        return _scans.Where(static scan => scan.Value is not null)
            .Select(NewSplitJob)
            .Any(job => job.Name == holder && IsStale(job));
    }

    private bool IsStale(ModelJob job) => FindSameTry(job) is not { IsAccepted: true };

    /// <summary>Each run tries a job once, unless something changed since.</summary>
    private bool MustRun(ModelJob job, int run)
    {
        var isTriedInRun = FindSameTry(job)?.Run == run;
        return IsStale(job) && !isTriedInRun;
    }

    /// <summary>Returns the latest try if nothing that the job depends on changed since.</summary>
    private Tried? FindSameTry(ModelJob job)
    {
        var latest = _latest.GetValueOrDefault(job.Name);
        if (latest is null || latest.RuleVersion != job.Version)
        {
            return null;
        }
        var current = job.Observe();
        if (!latest.Observed.Equals(current))
        {
            return null;
        }
        return latest;
    }

    private PassEnding ExecuteRule(ModelPass pass, List<ModelJob> jobs, int chunkSize)
    {
        foreach (var chunk in jobs.Chunk(chunkSize))
        {
            var actions = chunk
                .Where(static job => !job.FindsSeveral())
                .Select(job => pass.ChooseAction(job.Name));
            var ending = FindEnding(actions);
            ExecuteChunk(pass, chunk, ending);
            if (ending != PassEnding.ReachedEnd)
            {
                return ending;
            }
        }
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
            if (job.FindsSeveral())
            {
                // The code of the rule does not see it.
                Attempts.Add(new ModelAttempt(job.Rule, SavedEnding.Failed, SavedFailure.SeveralFound));
                _latest[job.Name] = new Tried(
                    Run: pass.Run,
                    RuleVersion: job.Version,
                    observed,
                    IsAccepted: false);
                continue;
            }
            var attempt = NewSilentAttempt(job, ending);
            if (!stopped)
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
                    attempt = Report(job, action, isChanged: isChanged) ?? attempt;
                }
            }
            Attempts.Add(attempt);
            var isAccepted = attempt.Ending == SavedEnding.Accepted;
            if (isAccepted)
            {
                job.Save(_saveCount);
            }
            _latest[job.Name] = new Tried(
                Run: pass.Run,
                RuleVersion: job.Version,
                observed,
                IsAccepted: isAccepted);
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

    /// <summary>Returns the attempt of a job that reports nothing.</summary>
    private static ModelAttempt NewSilentAttempt(ModelJob job, PassEnding ending)
    {
        return ending switch
        {
            PassEnding.ReachedEnd => new ModelAttempt(job.Rule, SavedEnding.Failed, SavedFailure.NoResult),
            PassEnding.Threw => new ModelAttempt(job.Rule, SavedEnding.Cancelled, Failure: null),
            PassEnding.Crashed => new ModelAttempt(job.Rule, Ending: null, Failure: null),
            _ => throw new InvalidOperationException("Unknown ending."),
        };
    }

    /// <summary>Returns null if the job reports nothing.</summary>
    private static ModelAttempt? Report(ModelJob job, JobAction action, bool isChanged)
    {
        return action switch
        {
            JobAction.Complete or JobAction.ChangeAndComplete when isChanged =>
                new ModelAttempt(job.Rule, SavedEnding.Rejected, Failure: null),
            JobAction.Complete or JobAction.ChangeAndComplete =>
                new ModelAttempt(job.Rule, SavedEnding.Accepted, Failure: null),
            JobAction.Fail => new ModelAttempt(job.Rule, SavedEnding.Failed, SavedFailure.Host),
            JobAction.ReportNothing or JobAction.Throw or JobAction.Crash => null,
            _ => throw new ArgumentOutOfRangeException(nameof(action)),
        };
    }

    internal sealed record ModelAttempt(string Rule, SavedEnding? Ending, SavedFailure? Failure);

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
    /// <param name="Change">What <see cref="JobAction.ChangeAndComplete" /> does.</param>
    /// <param name="Save">Saves what the job outputs, given the number of the save.</param>
    private sealed record ModelJob(
        string Name,
        string Rule,
        int Version,
        Func<object> Observe,
        Action Change,
        Action<int> Save)
    {
        /// <summary>Whether a lookup finds several facts.</summary>
        internal Func<bool> FindsSeveral { get; init; } = static () => false;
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

    private sealed record Tried(int Run, int RuleVersion, object Observed, bool IsAccepted);
}

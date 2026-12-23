namespace FactsLib.Tests;

/// <summary>What the function of a rule does with a job.</summary>
internal enum JobAction
{
    Complete,

    /// <summary>Change the scan that the job read, then complete. Only for "split".</summary>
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
    bool WithoutClassify,
    Func<string, JobAction> ChooseAction);

/// <summary>
/// Says what running <see cref="ThesisRules" /> should do, in the simplest way that is right. The pages of a scan
/// are named after the first letter of its path, so scans with the same first letter output the same facts.
/// </summary>
internal sealed class RunningModel
{
    private readonly List<ModelFact<string, Scan>> _scans = [];
    private readonly List<ModelFact<PageKey, ScanPage>> _pages = [];

    /// <summary>What "split" depends on in a scan. "classify" depends on the whole page.</summary>
    private static object GetProjection(object fact) => fact is Scan scan ? scan.PageCount : fact;

    private readonly Dictionary<PageKey, Classification> _classifications = [];

    /// <summary>The names of the jobs whose code ran, in order.</summary>
    internal List<string> Ran { get; } = [];

    /// <summary>The attempts of all runs, in order.</summary>
    internal List<ModelAttempt> Attempts { get; } = [];

    /// <summary>How each run ended, in order, or null if it did not end yet.</summary>
    internal List<SavedRunEnding?> Runs { get; } = [];

    internal int ClassifyVersion { get; set; } = 1;

    internal IEnumerable<ScanPage> Pages => CurrentPages.Select(static page => page.Value!);

    internal IEnumerable<Classification> Classifications
    {
        get
        {
            return CurrentPages.Select(page => _classifications.GetValueOrDefault(page.Key))
                .OfType<Classification>();
        }
    }

    private IEnumerable<ModelFact<PageKey, ScanPage>> CurrentPages => _pages.Where(IsCurrent);

    internal static string NameOf(Scan scan) => $"split {scan.Path}";

    internal static string NameOf(PageKey page) => $"classify {page.Pdf} {page.Number}";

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

    internal static ScanPage[] SplitScan(Scan scan)
    {
        var pages = new ScanPage[scan.PageCount];
        for (var i = 0; i < pages.Length; i++)
        {
            var key = new PageKey(scan.Path[..1], Number: i + 1);
            pages[i] = new ScanPage(key, $"{scan.Path}, {scan.PageCount} pages");
        }
        return pages;
    }

    internal static Classification ClassifyPage(ScanPage page) =>
        new(page.Key, DocType.Other, Name: page.Text, Count: null);

    internal void Record(Scan scan)
    {
        var saved = FindOrAdd(_scans, scan.Path);
        saved.Set(scan);
    }

    /// <summary>Does nothing if the scan was never recorded.</summary>
    internal void Retract(string path)
    {
        var saved = _scans.Find(scan => scan.Key == path);
        saved?.Set(null);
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
        var splits = _scans.FindAll(scan => scan.MustRun(version: 1, run: pass.Run));
        var splitDone = ExecuteRule(
            pass,
            splits,
            rule: "split",
            version: 1,
            chunkSize: pass.SplitChunkSize,
            getName: static scan => NameOf(scan.Value!),
            change: static scan =>
            {
                var changed = ChangeScan(scan.Value!);
                scan.Set(changed);
            },
            save: SaveSplit);
        if (splitDone != PassEnding.ReachedEnd || pass.WithoutClassify)
        {
            return splitDone;
        }

        var classifies = CurrentPages
            .Where(page => page.MustRun(version: ClassifyVersion, run: pass.Run) && !IsBlocked(page))
            .ToList();
        var classifyDone = ExecuteRule(
            pass,
            classifies,
            rule: "classify",
            version: ClassifyVersion,
            chunkSize: pass.ClassifyChunkSize,
            getName: static page => NameOf(page.Key),
            change: static _ => { },
            save: SaveClassify);
        return classifyDone;
    }

    /// <summary>A page needs the scan that it is from.</summary>
    private bool IsCurrent(ModelFact<PageKey, ScanPage> page) =>
        page.Value is not null && _scans.Exists(scan => scan.Key == page.MadeBy && scan.Value is not null);

    /// <summary>A page waits for the scan it is from.</summary>
    private bool IsBlocked(ModelFact<PageKey, ScanPage> page) =>
        _scans.Exists(scan => scan.Key == page.MadeBy && scan.IsStale(version: 1));

    private PassEnding ExecuteRule<TKey, TFact>(
        ModelPass pass,
        List<ModelFact<TKey, TFact>> anchors,
        string rule,
        int version,
        int chunkSize,
        Func<ModelFact<TKey, TFact>, string> getName,
        Action<ModelFact<TKey, TFact>> change,
        Func<ModelFact<TKey, TFact>, bool> save)
        where TKey : notnull
        where TFact : class
    {
        foreach (var chunk in anchors.Chunk(chunkSize))
        {
            var ending = FindEnding(chunk.Select(anchor => pass.ChooseAction(getName(anchor))));
            var silentEnding = ending switch
            {
                PassEnding.ReachedEnd => new ModelAttempt(rule, SavedEnding.Failed, SavedFailure.NoResult),
                PassEnding.Threw => new ModelAttempt(rule, SavedEnding.Cancelled, Failure: null),
                PassEnding.Crashed => new ModelAttempt(rule, Ending: null, Failure: null),
                _ => throw new InvalidOperationException("Unknown ending."),
            };
            var stopped = false;
            foreach (var anchor in chunk)
            {
                var observed = GetProjection(anchor.Value!);
                var attempt = silentEnding;
                if (!stopped)
                {
                    var name = getName(anchor);
                    Ran.Add(name);
                    var action = pass.ChooseAction(name);
                    stopped = action is JobAction.Throw or JobAction.Crash;
                    if (action == JobAction.ChangeAndComplete)
                    {
                        change(anchor);
                    }
                    if (ending != PassEnding.Crashed)
                    {
                        var current = GetProjection(anchor.Value!);
                        var isChanged = !current.Equals(observed);
                        attempt = Report(rule, action, isChanged: isChanged, () => save(anchor)) ?? silentEnding;
                    }
                }
                Attempts.Add(attempt);
                var isAccepted = attempt.Ending == SavedEnding.Accepted;
                anchor.SetTried(run: pass.Run, ruleVersion: version, observed, isAccepted: isAccepted);
            }
            if (ending != PassEnding.ReachedEnd)
            {
                return ending;
            }
        }
        return PassEnding.ReachedEnd;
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

    /// <summary>Returns null if the job reports nothing.</summary>
    private static ModelAttempt? Report(string rule, JobAction action, bool isChanged, Func<bool> save)
    {
        return action switch
        {
            JobAction.Complete or JobAction.ChangeAndComplete when isChanged =>
                new ModelAttempt(rule, SavedEnding.Rejected, Failure: null),
            JobAction.Complete or JobAction.ChangeAndComplete when save() =>
                new ModelAttempt(rule, SavedEnding.Accepted, Failure: null),
            JobAction.Complete or JobAction.ChangeAndComplete => new ModelAttempt(rule, SavedEnding.Failed, SavedFailure.KeyTaken),
            JobAction.Fail => new ModelAttempt(rule, SavedEnding.Failed, SavedFailure.Host),
            JobAction.ReportNothing or JobAction.Throw or JobAction.Crash => null,
            _ => throw new ArgumentOutOfRangeException(nameof(action)),
        };
    }

    /// <summary>
    /// Returns false if another scan already output one of the pages, even if that scan was retracted since.
    /// </summary>
    private bool SaveSplit(ModelFact<string, Scan> scan)
    {
        var pages = SplitScan(scan.Value!);
        var keys = pages.Select(static page => page.Key)
            .ToHashSet();
        var ofOthers = _pages.Where(page => page.Value is not null && page.MadeBy != scan.Key);
        if (ofOthers.Any(page => keys.Contains(page.Key)))
        {
            return false;
        }
        foreach (var leftOut in _pages.Where(page => page.MadeBy == scan.Key && !keys.Contains(page.Key)))
        {
            leftOut.Set(null);
        }
        foreach (var page in pages)
        {
            var saved = FindOrAdd(_pages, page.Key);
            saved.Set(page);
            saved.MadeBy = scan.Key;
        }
        return true;
    }

    private bool SaveClassify(ModelFact<PageKey, ScanPage> page)
    {
        _classifications[page.Key] = ClassifyPage(page.Value!);
        return true;
    }

    private static ModelFact<TKey, TFact> FindOrAdd<TKey, TFact>(List<ModelFact<TKey, TFact>> facts, TKey key)
        where TKey : notnull
        where TFact : class
    {
        var found = facts.Find(fact => EqualityComparer<TKey>.Default.Equals(fact.Key, key));
        if (found is null)
        {
            found = new ModelFact<TKey, TFact>(key);
            facts.Add(found);
        }
        return found;
    }

    internal sealed record ModelAttempt(string Rule, SavedEnding? Ending, SavedFailure? Failure);

    /// <summary>A fact, and the latest attempt of the job that it anchors.</summary>
    private sealed class ModelFact<TKey, TFact>(TKey key)
        where TKey : notnull
        where TFact : class
    {
        private Tried? _latest;

        internal TKey Key { get; } = key;

        /// <summary>Null while the fact is retracted.</summary>
        internal TFact? Value { get; private set; }

        /// <summary>The path of the scan whose job output this fact.</summary>
        internal string? MadeBy { get; set; }

        internal void Set(TFact? value) => Value = value;

        internal void SetTried(int run, int ruleVersion, object observed, bool isAccepted) =>
            _latest = new Tried(Run: run, RuleVersion: ruleVersion, observed, IsAccepted: isAccepted);

        internal bool IsStale(int version) => Value is not null && FindSameTry(version) is not { IsAccepted: true };

        /// <summary>Each run tries a job once, unless something changed since.</summary>
        internal bool MustRun(int version, int run)
        {
            var isTriedInRun = FindSameTry(version)?.Run == run;
            return IsStale(version) && !isTriedInRun;
        }

        /// <summary>Returns the latest try if nothing that the job depends on changed since.</summary>
        private Tried? FindSameTry(int version)
        {
            if (_latest is null || _latest.RuleVersion != version)
            {
                return null;
            }
            var current = GetProjection(Value!);
            if (!_latest.Observed.Equals(current))
            {
                return null;
            }
            return _latest;
        }

        private sealed record Tried(int Run, int RuleVersion, object Observed, bool IsAccepted);
    }
}

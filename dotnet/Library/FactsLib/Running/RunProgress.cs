using System.Runtime.InteropServices;
using FactsLib.Native;

namespace FactsLib;

/// <summary>How far <see cref="Run.ExecuteAll" /> is. It never changes, so it can be kept.</summary>
public sealed class RunProgress
{
    internal RunProgress(ProgressStep step, RunTotals run, RuleProgress rule, ChunkProgress? chunk)
    {
        Step = step;
        Run = run;
        Rule = rule;
        Chunk = chunk;
    }

    /// <summary>What just happened.</summary>
    public ProgressStep Step { get; }

    /// <summary>All rules so far, with the current one.</summary>
    public RunTotals Run { get; }

    /// <summary>The current rule.</summary>
    public RuleProgress Rule { get; }

    /// <summary>The chunk that started or ended, or null if it was a rule.</summary>
    public ChunkProgress? Chunk { get; }

    /// <inheritdoc />
    public override string ToString() => $"{Step}: {Rule.Rule.Name}, rule {Run.RuleNumber} of {Run.RuleCount}";
}

/// <summary>What happened in <see cref="Run.ExecuteAll" />.</summary>
public enum ProgressStep
{
    /// <summary>The jobs of a rule were counted. Also reported if none must run.</summary>
    RuleStarted,

    /// <summary>A chunk was claimed, and its jobs run next.</summary>
    ChunkStarted,

    /// <summary>The results of a chunk were saved.</summary>
    ChunkFinished,

    /// <summary>A rule has no more jobs to run.</summary>
    RuleFinished,
}

/// <summary>The sums over the rules that started.</summary>
/// <remarks>
/// They do not say how much is left, because what the later rules must do depends on the results of the earlier ones.
/// </remarks>
[StructLayout(LayoutKind.Auto)]
public readonly record struct RunTotals
{
    internal RunTotals(int ruleNumber, int ruleCount, JobCounts atStart, JobResults soFar)
    {
        RuleNumber = ruleNumber;
        RuleCount = ruleCount;
        AtStart = atStart;
        SoFar = soFar;
    }

    /// <summary>The number of the current rule, from 1.</summary>
    public int RuleNumber { get; }

    /// <summary>How many rules there are, without <see cref="ExecuteAllOptions.WithoutRules" />.</summary>
    public int RuleCount { get; }

    /// <summary>The jobs of each rule when it started.</summary>
    public JobCounts AtStart { get; }

    /// <summary>How the jobs ended that did.</summary>
    public JobResults SoFar { get; }
}

/// <summary>How far a rule is.</summary>
[StructLayout(LayoutKind.Auto)]
public readonly record struct RuleProgress
{
    internal RuleProgress(IRule rule, JobCounts atStart, JobResults soFar)
    {
        Rule = rule;
        AtStart = atStart;
        SoFar = soFar;
    }

    /// <summary>The rule.</summary>
    public IRule Rule { get; }

    /// <summary>Its jobs when it started.</summary>
    public JobCounts AtStart { get; }

    /// <summary>How those ended that did.</summary>
    public JobResults SoFar { get; }

    internal RuleProgress With(JobResults results) => new(Rule, AtStart, SoFar.Add(results));
}

/// <summary>A chunk of a rule.</summary>
[StructLayout(LayoutKind.Auto)]
public readonly record struct ChunkProgress
{
    internal ChunkProgress(int number, int jobCount, int chunksLeft)
    {
        Number = number;
        JobCount = jobCount;
        ChunksLeft = chunksLeft;
    }

    /// <summary>Its number in the rule, from 1.</summary>
    public int Number { get; }

    /// <summary>How many jobs it has.</summary>
    public int JobCount { get; }

    /// <summary>
    /// How many chunks come after it, if each claims as many jobs. There can be fewer, because jobs that no longer need
    /// to run are left out.
    /// </summary>
    public int ChunksLeft { get; }
}

/// <summary>How many jobs of a rule were in each state. If there is a closure, only its jobs count.</summary>
[StructLayout(LayoutKind.Auto)]
public readonly record struct JobCounts
{
    internal JobCounts(in NativeJobCounts counts)
    {
        ToRun = checked((int) counts.ToRun);
        Unchanged = checked((int) counts.Unchanged);
        Blocked = checked((int) counts.Blocked);
        SeveralFound = checked((int) counts.SeveralFound);
        FailedBefore = checked((int) counts.FailedBefore);
        UpToDate = checked((int) counts.UpToDate);
    }

    /// <summary>Jobs that the run claims.</summary>
    public int ToRun { get; private init; }

    /// <summary>
    /// Jobs that read something that has a new version from this run, but nothing that they depend on changed.
    /// </summary>
    public int Unchanged { get; private init; }

    /// <summary>Jobs that wait for another job, or for a fact that does not exist.</summary>
    public int Blocked { get; private init; }

    /// <summary>
    /// Jobs for which a lookup finds several facts. They are saved as failed without running, so they are not in
    /// <see cref="JobResults.Failed" />.
    /// </summary>
    public int SeveralFound { get; private init; }

    /// <summary>Jobs that must run, but that <see cref="FailedJobs" /> leaves out.</summary>
    public int FailedBefore { get; private init; }

    /// <summary>Jobs that need not run.</summary>
    public int UpToDate { get; private init; }

    internal JobCounts Add(JobCounts other)
    {
        return new JobCounts
        {
            ToRun = ToRun + other.ToRun,
            Unchanged = Unchanged + other.Unchanged,
            Blocked = Blocked + other.Blocked,
            SeveralFound = SeveralFound + other.SeveralFound,
            FailedBefore = FailedBefore + other.FailedBefore,
            UpToDate = UpToDate + other.UpToDate,
        };
    }
}

/// <summary>How many jobs ended in each way.</summary>
[StructLayout(LayoutKind.Auto)]
public readonly record struct JobResults
{
    internal JobResults(in NativeChunkCounts counts)
    {
        Accepted = checked((int) counts.Accepted);
        Rejected = checked((int) counts.Rejected);
        Failed = checked((int) counts.Failed);
    }

    /// <summary>Jobs whose results were saved.</summary>
    public int Accepted { get; private init; }

    /// <summary>Jobs whose results were not saved, because something that they depend on changed meanwhile.</summary>
    public int Rejected { get; private init; }

    /// <summary>Jobs that failed or reported nothing.</summary>
    public int Failed { get; private init; }

    internal JobResults Add(JobResults other)
    {
        return new JobResults
        {
            Accepted = Accepted + other.Accepted,
            Rejected = Rejected + other.Rejected,
            Failed = Failed + other.Failed,
        };
    }
}

/// <summary>Reports how far a pass over the rules is.</summary>
/// <param name="progress">Receives the reports, or null for none.</param>
/// <param name="ruleCount">How many rules the pass has.</param>
internal sealed class RunReporter(IProgress<RunProgress>? progress, int ruleCount)
{
    private int _ruleNumber;
    /// <summary>The sums over the rules before the current one.</summary>
    private JobCounts _atStart;
    private JobResults _soFar;

    internal void RuleStarted(FrontierState frontier)
    {
        _ruleNumber++;
        Report(ProgressStep.RuleStarted, frontier.RuleProgress);
    }

    internal void ChunkStarted(FrontierState frontier) =>
        Report(ProgressStep.ChunkStarted, frontier.RuleProgress, frontier.ChunkProgress);

    internal void ChunkFinished(FrontierState frontier) =>
        Report(ProgressStep.ChunkFinished, frontier.RuleProgress, frontier.ChunkProgress);

    internal void RuleFinished(FrontierState frontier)
    {
        var rule = frontier.RuleProgress;
        Report(ProgressStep.RuleFinished, rule);
        _atStart = _atStart.Add(rule.AtStart);
        _soFar = _soFar.Add(rule.SoFar);
    }

    private void Report(ProgressStep step, RuleProgress rule, ChunkProgress? chunk = null)
    {
        if (progress is null)
        {
            return;
        }
        var atStart = _atStart.Add(rule.AtStart);
        var soFar = _soFar.Add(rule.SoFar);
        var run = new RunTotals(ruleNumber: _ruleNumber, ruleCount: ruleCount, atStart, soFar);
        progress.Report(new RunProgress(step, run, rule, chunk));
    }
}

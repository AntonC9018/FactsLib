using System.Runtime.InteropServices;

namespace FactsLib.Tests;

/// <summary>What a pass says about how far it is.</summary>
internal sealed record ModelReport(
    ProgressStep Step,
    string Rule,
    ModelCounts RuleAtStart,
    ModelResults RuleSoFar,
    int RuleNumber,
    int RuleCount,
    ModelCounts RunAtStart,
    ModelResults RunSoFar,
    int? Chunk,
    int? ChunkJobCount)
{
    internal static ModelReport Of(RunProgress progress)
    {
        var ruleAtStart = ModelCounts.Of(progress.Rule.AtStart);
        var ruleSoFar = ModelResults.Of(progress.Rule.SoFar);
        var runAtStart = ModelCounts.Of(progress.Run.AtStart);
        var runSoFar = ModelResults.Of(progress.Run.SoFar);
        return new ModelReport(
            progress.Step,
            progress.Rule.Rule.Name,
            RuleAtStart: ruleAtStart,
            RuleSoFar: ruleSoFar,
            RuleNumber: progress.Run.RuleNumber,
            RuleCount: progress.Run.RuleCount,
            RunAtStart: runAtStart,
            RunSoFar: runSoFar,
            Chunk: progress.Chunk?.Number,
            ChunkJobCount: progress.Chunk?.JobCount);
    }
}

/// <summary>How many jobs are in each state. The model does not tell unchanged jobs from the others up to date.</summary>
[StructLayout(LayoutKind.Auto)]
internal record struct ModelCounts(int ToRun, int NotStale, int Blocked, int SeveralFound, int FailedBefore)
{
    internal static ModelCounts Of(JobCounts counts)
    {
        return new ModelCounts(
            ToRun: counts.ToRun,
            NotStale: counts.Unchanged + counts.UpToDate,
            Blocked: counts.Blocked,
            SeveralFound: counts.SeveralFound,
            FailedBefore: counts.FailedBefore);
    }

    public static ModelCounts operator +(ModelCounts left, ModelCounts right)
    {
        return new ModelCounts(
            ToRun: left.ToRun + right.ToRun,
            NotStale: left.NotStale + right.NotStale,
            Blocked: left.Blocked + right.Blocked,
            SeveralFound: left.SeveralFound + right.SeveralFound,
            FailedBefore: left.FailedBefore + right.FailedBefore);
    }
}

[StructLayout(LayoutKind.Auto)]
internal record struct ModelResults(int Accepted, int Rejected, int Failed)
{
    internal static ModelResults Of(JobResults results) =>
        new(Accepted: results.Accepted, Rejected: results.Rejected, Failed: results.Failed);

    public static ModelResults operator +(ModelResults left, ModelResults right)
    {
        return new ModelResults(
            Accepted: left.Accepted + right.Accepted,
            Rejected: left.Rejected + right.Rejected,
            Failed: left.Failed + right.Failed);
    }
}

/// <summary>Says what a pass should report.</summary>
internal sealed class ModelReporter(List<ModelReport> reports, int ruleCount)
{
    private string _rule = "";
    private int _ruleNumber;
    private int _chunkNumber;
    private int _chunkJobCount;
    private ModelCounts _ruleAtStart;
    private ModelCounts _runAtStart;
    private ModelResults _ruleSoFar;
    private ModelResults _runSoFar;

    internal void StartRule(string rule, ModelCounts atStart)
    {
        _rule = rule;
        _ruleNumber++;
        _chunkNumber = 0;
        _ruleAtStart = atStart;
        _ruleSoFar = default;
        _runAtStart += atStart;
        Report(ProgressStep.RuleStarted);
    }

    internal void StartChunk(int jobCount)
    {
        _chunkNumber++;
        _chunkJobCount = jobCount;
        Report(ProgressStep.ChunkStarted);
    }

    internal void FinishChunk(IEnumerable<RunningModel.ModelAttempt> attempts)
    {
        foreach (var attempt in attempts.Where(static attempt => attempt.Failure != SavedFailure.SeveralFound))
        {
            var result = attempt.Ending switch
            {
                SavedEnding.Accepted => new ModelResults(Accepted: 1, Rejected: 0, Failed: 0),
                SavedEnding.Rejected => new ModelResults(Accepted: 0, Rejected: 1, Failed: 0),
                SavedEnding.Failed => new ModelResults(Accepted: 0, Rejected: 0, Failed: 1),
                _ => throw new InvalidOperationException("The chunk did not finish."),
            };
            _ruleSoFar += result;
            _runSoFar += result;
        }
        Report(ProgressStep.ChunkFinished);
    }

    internal void FinishRule() => Report(ProgressStep.RuleFinished);

    private void Report(ProgressStep step)
    {
        int? chunk = null;
        int? chunkJobCount = null;
        if (step is ProgressStep.ChunkStarted or ProgressStep.ChunkFinished)
        {
            chunk = _chunkNumber;
            chunkJobCount = _chunkJobCount;
        }
        var report = new ModelReport(
            step,
            _rule,
            RuleAtStart: _ruleAtStart,
            RuleSoFar: _ruleSoFar,
            RuleNumber: _ruleNumber,
            RuleCount: ruleCount,
            RunAtStart: _runAtStart,
            RunSoFar: _runSoFar,
            Chunk: chunk,
            ChunkJobCount: chunkJobCount);
        reports.Add(report);
    }
}

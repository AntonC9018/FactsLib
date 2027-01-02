namespace FactsLib.Tests;

/// <summary>An attempt of a job, as later runs see it.</summary>
/// <param name="Job">The name of the job.</param>
/// <param name="Run">The number of the run.</param>
/// <param name="RuleVersion">The version of the rule.</param>
/// <param name="Observed">What the job depended on.</param>
/// <param name="Read">The facts that it read.</param>
/// <param name="Ending">Null if the process ended first.</param>
internal sealed record ModelTry(
    string Job,
    int Run,
    int RuleVersion,
    object Observed,
    List<ModelRead> Read,
    SavedEnding? Ending)
{
    /// <summary>Whether the job was asked to run again after this.</summary>
    internal bool IsRerunRequested { get; set; }
}

/// <summary>A version of a fact that a job reads.</summary>
/// <param name="Fact">Names the kind and the key.</param>
/// <param name="MadeBy">The attempt that output it, or null if a user did.</param>
internal sealed record ModelRead(string Fact, ModelTry? MadeBy);

/// <param name="StartFacts">Names them, as <see cref="ModelRead.Fact" />.</param>
/// <param name="IsDownstream">Otherwise it is upstream.</param>
/// <param name="Closure">What the engine gets.</param>
internal sealed record ModelClosure(List<string> StartFacts, bool IsDownstream, Closure Closure);

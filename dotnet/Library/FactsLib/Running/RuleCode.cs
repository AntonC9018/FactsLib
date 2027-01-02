namespace FactsLib;

/// <summary>A rule and the code that runs its jobs, from <see cref="Rule{TInputs, TOutput}.RunWith" />.</summary>
public sealed class RuleCode
{
    private readonly int _chunkSize;
    private readonly Func<ChunkState, CancellationToken, Task> _function;

    internal RuleCode(RuleSchema rule, int chunkSize, Func<ChunkState, CancellationToken, Task> function)
    {
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(chunkSize);
        Rule = rule;
        _chunkSize = chunkSize;
        _function = function;
    }

    internal RuleSchema Rule { get; }

    /// <summary>Runs all jobs of the rule that must run now.</summary>
    /// <param name="run">The run that claims the jobs.</param>
    /// <param name="options">Which jobs to run.</param>
    /// <param name="reporter">Reports how far the rule is.</param>
    /// <param name="ct">Cancels the jobs that have no result yet.</param>
    internal async Task Execute(Run run, FrontierOptions options, RunReporter reporter, CancellationToken ct)
    {
        const string call = nameof(Run.ExecuteAll);
        var frontier = await run.OpenFrontier(Rule, options, call, ct)
            .ConfigureAwait(false);
        await using (frontier.ConfigureAwait(false))
        {
            reporter.RuleStarted(frontier);
            while (true)
            {
                var chunk = await frontier.Claim(_chunkSize, call, ct)
                    .ConfigureAwait(false);
                if (chunk is null)
                {
                    reporter.RuleFinished(frontier);
                    return;
                }
                await using (chunk.ConfigureAwait(false))
                {
                    reporter.ChunkStarted(frontier);
                    await _function(chunk, ct)
                        .ConfigureAwait(false);
                    await chunk.Finish(call, ct)
                        .ConfigureAwait(false);
                    reporter.ChunkFinished(frontier);
                }
            }
        }
    }
}

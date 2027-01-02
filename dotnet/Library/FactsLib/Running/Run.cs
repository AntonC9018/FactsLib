using FactsLib.Native;

namespace FactsLib;

/// <summary>Says what <see cref="Run.ExecuteAll" /> runs.</summary>
public sealed class ExecuteAllOptions
{
    /// <summary>The rules to run, in any order, each with the code that runs its jobs.</summary>
    public required IReadOnlyList<RuleCode> Rules { get; init; }

    /// <summary>The rules not to run. Every declared rule must be here or in <see cref="Rules" />.</summary>
    public IReadOnlyList<IRule> WithoutRules { get; init; } = [];

    /// <summary>Runs only the jobs in it. By default, all jobs that must run do.</summary>
    public Closure? Closure { get; init; }

    /// <inheritdoc cref="FrontierOptions.BlockedBy" />
    public BlockingJobs BlockedBy { get; init; } = BlockingJobs.OfCurrentFacts;

    /// <inheritdoc cref="FrontierOptions.FailedJobs" />
    public FailedJobs FailedJobs { get; init; }

    /// <summary>
    /// Is told how far the run is, whenever a rule or chunk starts or ends. It is called directly between them, in
    /// order, so it must be fast. If it throws, the pass ends, and the exception reaches the caller.
    /// </summary>
    public IProgress<RunProgress>? Progress { get; init; }
}

/// <summary>
/// One pass over the work of a partition. Disposing it without <see cref="Finish" /> means that it was cancelled.
/// </summary>
public sealed class Run : IAsyncDisposable
{
    private readonly RunHandle _handle;
    private readonly SchemaModel _schema;
    private readonly IReadOnlyList<RuleSchema> _ruleOrder;
    /// <summary>The last claimed chunk, until it has ended.</summary>
    private volatile ChunkState? _openChunk;
    /// <summary>Whether the host was told that the results of the last chunk could not be saved.</summary>
    private volatile bool _lossReported;

    internal Run(RunHandle handle, RunId id, Partition partition)
    {
        _handle = handle;
        _schema = partition.Engine.Schema;
        _ruleOrder = partition.Engine.RuleOrder;
        Engine = partition.Engine;
        Id = id;
        Calls = new RunningCalls(owner: "run", handle, partition.Calls);
    }

    /// <summary>The id of the run in the database.</summary>
    public RunId Id { get; }

    internal FactsEngine Engine { get; }

    internal RunningCalls Calls { get; }

    /// <summary>
    /// Goes through the rules once, in the order they depend on each other, and calls the function of each for its
    /// jobs, chunk by chunk. An exception of a function ends the pass and reaches the caller.
    /// </summary>
    /// <exception cref="ArgumentException">A declared rule is not listed. Nothing was run then.</exception>
    public async Task ExecuteAll(ExecuteAllOptions options, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(options);
        var rules = InDependencyOrder(options);
        var frontierOptions = new FrontierOptions
        {
            Closure = options.Closure,
            BlockedBy = options.BlockedBy,
            FailedJobs = options.FailedJobs,
        };
        var reporter = new RunReporter(options.Progress, ruleCount: rules.Count);
        using var running = Calls.Enter(nameof(ExecuteAll), runsHostCode: true);
        foreach (var rule in rules)
        {
            await rule.Execute(this, frontierOptions, reporter, ct)
                .ConfigureAwait(false);
        }
    }

    private List<RuleCode> InDependencyOrder(ExecuteAllOptions options)
    {
        var codeByRule = new Dictionary<RuleSchema, RuleCode?>();
        void Add(RuleSchema rule, RuleCode? code)
        {
            _schema.EnsureRuleOwned(rule, nameof(options));
            if (!codeByRule.TryAdd(rule, code))
            {
                var message = $"Rule '{rule.Name}' is listed twice.";
                throw new ArgumentException(message: message, paramName: nameof(options));
            }
        }

        foreach (var code in options.Rules)
        {
            Add(code.Rule, code);
        }
        foreach (var rule in options.WithoutRules)
        {
            Add(rule.Schema, code: null);
        }

        var ordered = new List<RuleCode>();
        foreach (var rule in _ruleOrder)
        {
            if (!codeByRule.TryGetValue(rule, out var code))
            {
                var message = $"Rule '{rule.Name}' has no function. Add it to `{nameof(ExecuteAllOptions.Rules)}`, or to `{nameof(ExecuteAllOptions.WithoutRules)}` to leave it out.";
                throw new ArgumentException(message: message, paramName: nameof(options));
            }
            if (code is not null)
            {
                ordered.Add(code);
            }
        }
        return ordered;
    }

    // A rule either has classes for its inputs and outputs or not.
#pragma warning disable CR1001
    /// <summary>Finds the jobs of a rule that must run now. Rules that the rule depends on must run before.</summary>
    public Task<Frontier<TInputs, TOutput>> Frontier<TInputs, TOutput>(
        Rule<TInputs, TOutput> rule,
        CancellationToken ct) where TInputs : notnull
    {
        return Frontier(rule, new FrontierOptions(), ct);
    }

    /// <summary>
    /// Finds the jobs of a rule that must run now, as the options say. Rules that the rule depends on must run before.
    /// </summary>
    public async Task<Frontier<TInputs, TOutput>> Frontier<TInputs, TOutput>(
        Rule<TInputs, TOutput> rule,
        FrontierOptions options,
        CancellationToken ct) where TInputs : notnull
    {
        ArgumentNullException.ThrowIfNull(rule);
        ArgumentNullException.ThrowIfNull(options);
        var frontier = await OpenFrontier(rule.Schema, options, nameof(Frontier), ct)
            .ConfigureAwait(false);
        return new Frontier<TInputs, TOutput>(frontier, rule);
    }

    /// <summary>Finds the jobs of a rule that must run now. Rules that the rule depends on must run before.</summary>
    public Task<Frontier> Frontier(Rule rule, CancellationToken ct) => Frontier(rule, new FrontierOptions(), ct);

    /// <summary>
    /// Finds the jobs of a rule that must run now, as the options say. Rules that the rule depends on must run before.
    /// </summary>
    public async Task<Frontier> Frontier(Rule rule, FrontierOptions options, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(rule);
        ArgumentNullException.ThrowIfNull(options);
        var frontier = await OpenFrontier(rule.Schema, options, nameof(Frontier), ct)
            .ConfigureAwait(false);
        return new Frontier(frontier);
    }
#pragma warning restore CR1001

    /// <param name="rule">The rule.</param>
    /// <param name="options">Which of its jobs the frontier has.</param>
    /// <param name="call">The method that the host called.</param>
    /// <param name="ct">Stops the search for jobs.</param>
    internal async Task<FrontierState> OpenFrontier(
        RuleSchema rule,
        FrontierOptions options,
        string call,
        CancellationToken ct)
    {
        _schema.EnsureRuleOwned(rule, nameof(rule));
        ThrowIfChunkWasLost();
        ct.ThrowIfCancellationRequested();
        return await Calls.Run(
                call,
                () =>
                {
                    var frontier = options.Open(_handle, rule, Engine, ct, out var atStart);
                    return new FrontierState(frontier, rule, this, atStart);
                },
                ct)
            .ConfigureAwait(false);
    }

    /// <summary>Ends the run as finished, also if some of its jobs failed.</summary>
    /// <exception cref="InvalidOperationException">A chunk of the run is still open, or the run was finished before.</exception>
    public async Task Finish(CancellationToken ct)
    {
        ThrowIfChunkWasLost();
        ct.ThrowIfCancellationRequested();
        await Calls.Run(
                nameof(Finish),
                () => NativeCall.ThrowIfError(NativeMethods.RunFinish(_handle, out var error), in error),
                ct)
            .ConfigureAwait(false);
    }

    internal void ChunkStarted(ChunkState chunk) => _openChunk = chunk;

    /// <summary>Returns whether the chunk was still open.</summary>
    internal bool ChunkEnded(ChunkState chunk)
    {
        var openChunk = Interlocked.CompareExchange(location1: ref _openChunk, value: null, comparand: chunk);
        return openChunk == chunk;
    }

    /// <summary>
    /// Reports that the results of a chunk could not be saved when it was disposed. Disposing it did not throw, so
    /// that the host sees the exception that ended the chunk.
    /// </summary>
    internal void ThrowIfChunkWasLost()
    {
        if (_openChunk?.SaveError is { } error)
        {
            _lossReported = true;
            throw NewLossException(error);
        }
    }

    private static InvalidOperationException NewLossException(Exception error) =>
        new("The results of the last chunk could not be saved when it was disposed.", error);

    /// <summary>Closes the run, and cancels it if it was not finished.</summary>
    /// <exception cref="InvalidOperationException">
    /// A call on the run, or on something that came from it, was not awaited, or a chunk was not disposed. The run is
    /// closed anyway, but results that were not saved are lost. Also thrown if the results of the last chunk could not
    /// be saved when it was disposed, and no other call reported it.
    /// </exception>
    /// <exception cref="DatabaseException">
    /// The database could not be changed. The run is closed anyway, and counts as interrupted once another one starts.
    /// </exception>
    public async ValueTask DisposeAsync()
    {
        await Calls.Close()
            .ConfigureAwait(false);
        var forgotten = Interlocked.Exchange(location1: ref _openChunk, value: null);
        if (forgotten is null)
        {
            return;
        }
        if (forgotten.SaveError is not { } error)
        {
            throw new InvalidOperationException("A chunk was still open when its run was disposed. Its results are lost.");
        }
        if (!_lossReported)
        {
            throw NewLossException(error);
        }
    }
}

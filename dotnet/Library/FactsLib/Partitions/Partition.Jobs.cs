using FactsLib.Native;

namespace FactsLib;

public sealed partial class Partition
{
    /// <summary>Finds the jobs of <paramref name="rule" /> that are in any of the <paramref name="states" />.</summary>
    /// <remarks>
    /// The results are the jobs as they were when the query started to read. This runs no job and saves nothing.
    /// </remarks>
    /// <exception cref="ArgumentException">There are no <paramref name="states" />.</exception>
    public QueryResult<JobStatus<TInputs>> QueryJobs<TInputs, TOutput>(
        Rule<TInputs, TOutput> rule,
        JobStates states,
        CancellationToken ct) where TInputs : notnull
    {
        var jobs = new JobSelection(RequireOwned(rule));
        return NewJobs(JobQuery.Status, jobs, states, NewJobStatus<TInputs>, ct);
    }

    /// <summary>
    /// Finds the jobs of <paramref name="rule" /> that are in any of the <paramref name="states" /> and match
    /// <paramref name="filter" />.
    /// </summary>
    /// <inheritdoc cref="QueryJobs{TInputs, TOutput}(Rule{TInputs, TOutput}, JobStates, CancellationToken)" path="/remarks" />
    /// <exception cref="ArgumentException">There are no <paramref name="states" />, or the filter is for other jobs.</exception>
    public QueryResult<JobStatus<TInputs>> QueryJobs<TInputs, TOutput>(
        Rule<TInputs, TOutput> rule,
        JobStates states,
        Filter<TInputs> filter,
        CancellationToken ct) where TInputs : notnull
    {
        var schema = RequireOwned(rule);
        var jobs = new JobSelection(schema, filter.RequireFor(schema));
        return NewJobs(JobQuery.Status, jobs, states, NewJobStatus<TInputs>, ct);
    }

    /// <inheritdoc cref="QueryJobs{TInputs, TOutput}(Rule{TInputs, TOutput}, JobStates, CancellationToken)" />
    public QueryResult<JobStatus> QueryJobs(Rule rule, JobStates states, CancellationToken ct)
    {
        var jobs = new JobSelection(RequireOwned(rule));
        return NewJobs(JobQuery.Status, jobs, states, NewJobStatus, ct);
    }

    /// <inheritdoc cref="QueryJobs{TInputs, TOutput}(Rule{TInputs, TOutput}, JobStates, Filter{TInputs}, CancellationToken)" />
    public QueryResult<JobStatus> QueryJobs(Rule rule, JobStates states, Filter filter, CancellationToken ct)
    {
        var schema = RequireOwned(rule);
        var jobs = new JobSelection(schema, filter.RequireFor(schema));
        return NewJobs(JobQuery.Status, jobs, states, NewJobStatus, ct);
    }

    /// <summary>
    /// Finds the jobs of all rules that are in any of the <paramref name="states" />. A rule comes after those that
    /// output what it reads.
    /// </summary>
    /// <inheritdoc cref="QueryJobs{TInputs, TOutput}(Rule{TInputs, TOutput}, JobStates, CancellationToken)" path="/remarks" />
    /// <inheritdoc cref="QueryJobs{TInputs, TOutput}(Rule{TInputs, TOutput}, JobStates, CancellationToken)" path="/exception" />
    public QueryResult<JobStatus> QueryJobs(JobStates states, CancellationToken ct) =>
        NewJobs(JobQuery.Status, jobs: default, states, NewJobStatus, ct);

    /// <summary>
    /// Finds the jobs of <paramref name="rule" /> that are in any of the <paramref name="states" />, with what changed
    /// and what they wait for. That makes it slower than
    /// <see cref="QueryJobs{TInputs, TOutput}(Rule{TInputs, TOutput}, JobStates, CancellationToken)" />.
    /// </summary>
    /// <inheritdoc cref="QueryJobs{TInputs, TOutput}(Rule{TInputs, TOutput}, JobStates, CancellationToken)" path="/remarks" />
    /// <inheritdoc cref="QueryJobs{TInputs, TOutput}(Rule{TInputs, TOutput}, JobStates, CancellationToken)" path="/exception" />
    public QueryResult<JobDetails<TInputs>> QueryJobDetails<TInputs, TOutput>(
        Rule<TInputs, TOutput> rule,
        JobStates states,
        CancellationToken ct) where TInputs : notnull
    {
        var jobs = new JobSelection(RequireOwned(rule));
        return NewJobs(JobQuery.Details, jobs, states, NewJobDetails<TInputs>, ct);
    }

    /// <summary>
    /// Finds the jobs of <paramref name="rule" /> that are in any of the <paramref name="states" /> and match
    /// <paramref name="filter" />, with what changed and what they wait for.
    /// </summary>
    /// <inheritdoc cref="QueryJobs{TInputs, TOutput}(Rule{TInputs, TOutput}, JobStates, CancellationToken)" path="/remarks" />
    /// <inheritdoc cref="QueryJobs{TInputs, TOutput}(Rule{TInputs, TOutput}, JobStates, Filter{TInputs}, CancellationToken)" path="/exception" />
    public QueryResult<JobDetails<TInputs>> QueryJobDetails<TInputs, TOutput>(
        Rule<TInputs, TOutput> rule,
        JobStates states,
        Filter<TInputs> filter,
        CancellationToken ct) where TInputs : notnull
    {
        var schema = RequireOwned(rule);
        var jobs = new JobSelection(schema, filter.RequireFor(schema));
        return NewJobs(JobQuery.Details, jobs, states, NewJobDetails<TInputs>, ct);
    }

    /// <inheritdoc cref="QueryJobDetails{TInputs, TOutput}(Rule{TInputs, TOutput}, JobStates, CancellationToken)" />
    public QueryResult<JobDetails> QueryJobDetails(Rule rule, JobStates states, CancellationToken ct)
    {
        var jobs = new JobSelection(RequireOwned(rule));
        return NewJobs(JobQuery.Details, jobs, states, NewJobDetails, ct);
    }

    /// <inheritdoc cref="QueryJobDetails{TInputs, TOutput}(Rule{TInputs, TOutput}, JobStates, Filter{TInputs}, CancellationToken)" />
    public QueryResult<JobDetails> QueryJobDetails(Rule rule, JobStates states, Filter filter, CancellationToken ct)
    {
        var schema = RequireOwned(rule);
        var jobs = new JobSelection(schema, filter.RequireFor(schema));
        return NewJobs(JobQuery.Details, jobs, states, NewJobDetails, ct);
    }

    /// <summary>
    /// Finds the jobs of all rules that are in any of the <paramref name="states" />, with what changed and what they
    /// wait for. A rule comes after those that output what it reads.
    /// </summary>
    /// <inheritdoc cref="QueryJobs{TInputs, TOutput}(Rule{TInputs, TOutput}, JobStates, CancellationToken)" path="/remarks" />
    /// <inheritdoc cref="QueryJobs{TInputs, TOutput}(Rule{TInputs, TOutput}, JobStates, CancellationToken)" path="/exception" />
    public QueryResult<JobDetails> QueryJobDetails(JobStates states, CancellationToken ct) =>
        NewJobs(JobQuery.Details, jobs: default, states, NewJobDetails, ct);

    private static JobStatus<TInputs> NewJobStatus<TInputs>(JobRow row) where TInputs : notnull => new(row);

    private static JobStatus NewJobStatus(JobRow row) => new(row);

    private static JobDetails<TInputs> NewJobDetails<TInputs>(JobRow row) where TInputs : notnull => new(row);

    private static JobDetails NewJobDetails(JobRow row) => new(row);

    private RuleSchema RequireOwned(IRule rule)
    {
        ArgumentNullException.ThrowIfNull(rule);
        _engine.Schema.EnsureRuleOwned(rule.Schema, nameof(rule));
        return rule.Schema;
    }

    private QueryResult<T> NewJobs<T>(
        JobQuery query,
        JobSelection jobs,
        JobStates states,
        Func<JobRow, T> wrap,
        CancellationToken ct)
    {
        if (states == default)
        {
            throw new ArgumentException(message: "Name at least one state.", paramName: nameof(states));
        }
        return new QueryResult<T>(query.Name, this, Open, Read, ct);

        FactsErrorCode Open(PartitionHandle partition, out nint opened, out NativeError error)
        {
            using var filter = jobs.CompileFilter(_engine.RequireHandle());
            return query.Open(
                partition,
                jobs.RuleId,
                states.Flags,
                filter: filter.Handle,
                query: out opened,
                out error);
        }

        ResultPage<T>? Read(PageRequest request)
        {
            if (JobPage.Read(request, _engine.Schema) is not { } page)
            {
                return null;
            }
            var matches = jobs.FindLibraryFilter(row => new JobRow(page, row).Anchor);
            return new ResultPage<T>(page.Count, row => wrap(new JobRow(page, row)), matches);
        }
    }
}

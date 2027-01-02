using FactsLib.Native;

namespace FactsLib;

// Each overload names the jobs or the run in a different form, so CR1001 does not apply.
#pragma warning disable CR1001

public sealed partial class Partition
{
    /// <summary>
    /// Finds the attempts of all jobs of <paramref name="rule" />, the newest first.
    /// </summary>
    /// <remarks>
    /// Jobs whose anchor fact is gone by now count too.
    /// </remarks>
    public QueryResult<AttemptRecord<TInputs>> QueryAttempts<TInputs, TOutput>(
        Rule<TInputs, TOutput> rule,
        CancellationToken ct) where TInputs : notnull
    {
        var jobs = new JobSelection(RequireOwned(rule));
        return NewAttempts(AttemptQuery.Records, jobs, NewAttemptRecord<TInputs>, ct);
    }

    /// <summary>
    /// Finds the attempts of the jobs of <paramref name="rule" /> that match <paramref name="filter" />, the newest
    /// first.
    /// </summary>
    /// <inheritdoc cref="QueryAttempts{TInputs, TOutput}(Rule{TInputs, TOutput}, CancellationToken)" path="/remarks" />
    /// <exception cref="ArgumentException">The filter is for other jobs.</exception>
    public QueryResult<AttemptRecord<TInputs>> QueryAttempts<TInputs, TOutput>(
        Rule<TInputs, TOutput> rule,
        Filter<TInputs> filter,
        CancellationToken ct) where TInputs : notnull
    {
        var schema = RequireOwned(rule);
        var jobs = new JobSelection(schema, filter.RequireFor(schema));
        return NewAttempts(AttemptQuery.Records, jobs, NewAttemptRecord<TInputs>, ct);
    }

    /// <inheritdoc cref="QueryAttempts{TInputs, TOutput}(Rule{TInputs, TOutput}, CancellationToken)" />
    public QueryResult<AttemptRecord> QueryAttempts(Rule rule, CancellationToken ct)
    {
        var jobs = new JobSelection(RequireOwned(rule));
        return NewAttempts(AttemptQuery.Records, jobs, NewAttemptRecord, ct);
    }

    /// <inheritdoc cref="QueryAttempts{TInputs, TOutput}(Rule{TInputs, TOutput}, Filter{TInputs}, CancellationToken)" />
    public QueryResult<AttemptRecord> QueryAttempts(Rule rule, Filter filter, CancellationToken ct)
    {
        var schema = RequireOwned(rule);
        var jobs = new JobSelection(schema, filter.RequireFor(schema));
        return NewAttempts(AttemptQuery.Records, jobs, NewAttemptRecord, ct);
    }

    /// <summary>
    /// Finds the attempts of all rules in a run, the newest first. There are none if this partition has no such run.
    /// </summary>
    public QueryResult<AttemptRecord> QueryAttempts(RunId run, CancellationToken ct) =>
        NewRunAttempts(AttemptQuery.Records, run, NewAttemptRecord, ct);

    /// <summary>
    /// Finds the attempts of all jobs of <paramref name="rule" />, the newest first, with why each ran and what had
    /// changed.
    /// </summary>
    /// <remarks>
    /// Jobs whose anchor fact is gone by now count too.
    /// </remarks>
    public QueryResult<AttemptDetails<TInputs>> QueryAttemptDetails<TInputs, TOutput>(
        Rule<TInputs, TOutput> rule,
        CancellationToken ct) where TInputs : notnull
    {
        var jobs = new JobSelection(RequireOwned(rule));
        return NewAttempts(AttemptQuery.Details, jobs, NewAttemptDetails<TInputs>, ct);
    }

    /// <summary>
    /// Finds the attempts of the jobs of <paramref name="rule" /> that match <paramref name="filter" />, the newest
    /// first, with why each ran and what had changed.
    /// </summary>
    /// <inheritdoc cref="QueryAttemptDetails{TInputs, TOutput}(Rule{TInputs, TOutput}, CancellationToken)" path="/remarks" />
    /// <exception cref="ArgumentException">The filter is for other jobs.</exception>
    public QueryResult<AttemptDetails<TInputs>> QueryAttemptDetails<TInputs, TOutput>(
        Rule<TInputs, TOutput> rule,
        Filter<TInputs> filter,
        CancellationToken ct) where TInputs : notnull
    {
        var schema = RequireOwned(rule);
        var jobs = new JobSelection(schema, filter.RequireFor(schema));
        return NewAttempts(AttemptQuery.Details, jobs, NewAttemptDetails<TInputs>, ct);
    }

    /// <inheritdoc cref="QueryAttemptDetails{TInputs, TOutput}(Rule{TInputs, TOutput}, CancellationToken)" />
    public QueryResult<AttemptDetails> QueryAttemptDetails(Rule rule, CancellationToken ct)
    {
        var jobs = new JobSelection(RequireOwned(rule));
        return NewAttempts(AttemptQuery.Details, jobs, NewAttemptDetails, ct);
    }

    /// <inheritdoc cref="QueryAttemptDetails{TInputs, TOutput}(Rule{TInputs, TOutput}, Filter{TInputs}, CancellationToken)" />
    public QueryResult<AttemptDetails> QueryAttemptDetails(Rule rule, Filter filter, CancellationToken ct)
    {
        var schema = RequireOwned(rule);
        var jobs = new JobSelection(schema, filter.RequireFor(schema));
        return NewAttempts(AttemptQuery.Details, jobs, NewAttemptDetails, ct);
    }

    /// <summary>
    /// Finds the attempts of all rules in a run, the newest first, with why each ran and what had changed. There are
    /// none if this partition has no such run.
    /// </summary>
    public QueryResult<AttemptDetails> QueryAttemptDetails(RunId run, CancellationToken ct) =>
        NewRunAttempts(AttemptQuery.Details, run, NewAttemptDetails, ct);

    /// <summary>Finds the runs of this partition, the newest first.</summary>
    public QueryResult<RunRecord> QueryRuns(CancellationToken ct) =>
        new(nameof(QueryRuns), this, NativeMethods.QueryRuns, RunRecord.ReadPage, ct);

    /// <summary>
    /// Finds everything that the current fact with this key was made from: the job that made it, the facts which that
    /// read, the jobs that made those, and so on.
    /// </summary>
    /// <returns>The lineage, which must be disposed, or null if no current fact has the key.</returns>
    /// <remarks>
    /// A job that runs again and outputs the same value does not make the fact anew. So the lineage has the attempt that
    /// made the value, and the versions of the facts that it read then, which can be older than the current ones.
    /// </remarks>
    public async Task<Lineage?> QueryLineage<TKey>(TKey key, CancellationToken ct) where TKey : IFactKey
    {
        ct.ThrowIfCancellationRequested();
        Calls.ThrowIfClosed();
        using var batch = new KeyBatch(_engine.RequireHandle());
        batch.Add(_engine.Schema, key);
        return await Calls.Run(nameof(QueryLineage), () => ReadLineage(batch, ct), ct)
            .ConfigureAwait(false);
    }

    private Lineage? ReadLineage(KeyBatch key, CancellationToken ct)
    {
        using var cancel = NativeCancelScope.Create(ct);
#pragma warning disable CA2000 // The lineage keeps it, and an invalid one needs no disposal.
        var code = NativeMethods.QueryLineage(
            _handle,
            key: key,
            cancel.Handle,
            lineage: out var lineage,
            out var error);
#pragma warning restore CA2000
        NativeCall.ThrowIfError(code, in error, ct);
        if (lineage.IsInvalid)
        {
            return null;
        }
        return new Lineage(lineage, _engine);
    }

    private static AttemptRecord<TInputs> NewAttemptRecord<TInputs>(AttemptRow row) where TInputs : notnull => new(row);

    private static AttemptRecord NewAttemptRecord(AttemptRow row) => new(row);

    private static AttemptDetails<TInputs> NewAttemptDetails<TInputs>(AttemptRow row) where TInputs : notnull => new(row);

    private static AttemptDetails NewAttemptDetails(AttemptRow row) => new(row);

    private QueryResult<T> NewAttempts<T>(
        AttemptQuery query,
        JobSelection jobs,
        Func<AttemptRow, T> wrap,
        CancellationToken ct)
    {
        return new QueryResult<T>(
            query.Name,
            this,
            Open,
            request => ReadAttempts(request, jobs, wrap),
            ct);

        FactsErrorCode Open(PartitionHandle partition, out nint opened, out NativeError error)
        {
            using var filter = jobs.CompileFilter(_engine.RequireHandle());
            return query.OpenForRule(partition, jobs.RuleId, filter: filter.Handle, query: out opened, out error);
        }
    }

    private QueryResult<T> NewRunAttempts<T>(
        AttemptQuery query,
        RunId run,
        Func<AttemptRow, T> wrap,
        CancellationToken ct)
    {
        return new QueryResult<T>(
            query.Name,
            this,
            Open,
            request => ReadAttempts(request, jobs: default, wrap),
            ct);

        FactsErrorCode Open(PartitionHandle partition, out nint opened, out NativeError error) =>
            query.OpenForRun(partition, run, query: out opened, out error);
    }

    private ResultPage<T>? ReadAttempts<T>(PageRequest request, JobSelection jobs, Func<AttemptRow, T> wrap)
    {
        if (AttemptPage.Read(request, _engine.Schema) is not { } page)
        {
            return null;
        }
        var matches = jobs.FindLibraryFilter(row => new AttemptRow(page, row).Anchor);
        return new ResultPage<T>(page.Count, row => wrap(new AttemptRow(page, row)), matches);
    }
}

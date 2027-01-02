namespace FactsLib;

/// <summary>
/// One time that a job ran. It can be read until the query result or the engine is disposed.
/// </summary>
public readonly struct AttemptRecord<TInputs> where TInputs : notnull
{
    private readonly AttemptRow _row;

    internal AttemptRecord(AttemptRow row)
    {
        _row = row;
    }

    /// <summary>The id of the attempt in the database.</summary>
    public AttemptId Id => _row.Id;

    /// <summary>The run that it was part of.</summary>
    public RunId Run => _row.Run;

    /// <summary>
    /// What the job reads. Only the key of the anchor can be read, and reading anything else is an error.
    /// </summary>
    public Inputs<TInputs> Inputs => _row.GetInputs<TInputs>();

    /// <summary>Names the job.</summary>
    public JobReference Job => _row.Job;

    /// <summary>The version of the rule's code when it ran.</summary>
    public ImplementationVersion Version => _row.Version;

    /// <summary>When the job was claimed.</summary>
    public DateTimeOffset StartedAt => _row.StartedAt;

    /// <summary>When it ended. Null while it runs, or if nobody knows when it was interrupted.</summary>
    public DateTimeOffset? EndedAt => _row.EndedAt;

    /// <summary>How it ended, or null while it runs.</summary>
    public AttemptEnding? Ending => _row.Ending;

    /// <summary>Why it failed, or null if it did not.</summary>
    public string? Error => _row.Error;

    /// <inheritdoc />
    public override string ToString() => $"{Job}: {Ending?.ToString() ?? "Running"}";
}

/// <inheritdoc cref="AttemptRecord{TInputs}" />
public readonly struct AttemptRecord
{
    private readonly AttemptRow _row;

    internal AttemptRecord(AttemptRow row)
    {
        _row = row;
    }

    /// <inheritdoc cref="AttemptRecord{TInputs}.Id" />
    public AttemptId Id => _row.Id;

    /// <inheritdoc cref="AttemptRecord{TInputs}.Run" />
    public RunId Run => _row.Run;

    /// <inheritdoc cref="AttemptRecord{TInputs}.Job" />
    public JobReference Job => _row.Job;

    /// <inheritdoc cref="AttemptRecord{TInputs}.Version" />
    public ImplementationVersion Version => _row.Version;

    /// <inheritdoc cref="AttemptRecord{TInputs}.StartedAt" />
    public DateTimeOffset StartedAt => _row.StartedAt;

    /// <inheritdoc cref="AttemptRecord{TInputs}.EndedAt" />
    public DateTimeOffset? EndedAt => _row.EndedAt;

    /// <inheritdoc cref="AttemptRecord{TInputs}.Ending" />
    public AttemptEnding? Ending => _row.Ending;

    /// <inheritdoc cref="AttemptRecord{TInputs}.Error" />
    public string? Error => _row.Error;

    /// <inheritdoc />
    public override string ToString() => $"{Job}: {Ending?.ToString() ?? "Running"}";
}

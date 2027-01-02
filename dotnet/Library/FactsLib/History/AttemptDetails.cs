namespace FactsLib;

/// <summary>
/// An attempt as <see cref="AttemptRecord{TInputs}" />, with why it ran. It can be read until the query result or the
/// engine is disposed.
/// </summary>
public readonly struct AttemptDetails<TInputs> where TInputs : notnull
{
    private readonly AttemptRow _row;

    internal AttemptDetails(AttemptRow row)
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

    /// <summary>Why it ran, compared with the attempt before it.</summary>
    public StaleReasons Reasons => _row.Reasons;

    /// <summary>What it read differently than the attempt before it. Empty if there was none.</summary>
    /// <remarks>
    /// A lookup that finds several facts where there should be one reads none of them. If it found nothing
    /// before, <see cref="StaleReasons.InputsChanged" /> is set without a change here.
    /// </remarks>
    public IReadOnlyList<InputChange> Changes => _row.Changes;

    /// <summary>More about <see cref="Error" />, such as a stack trace, or null if there is nothing.</summary>
    public string? ErrorDetails => _row.ErrorDetails;

    /// <inheritdoc />
    public override string ToString() => $"{Job}: {Ending?.ToString() ?? "Running"}";
}

/// <inheritdoc cref="AttemptDetails{TInputs}" />
public readonly struct AttemptDetails
{
    private readonly AttemptRow _row;

    internal AttemptDetails(AttemptRow row)
    {
        _row = row;
    }

    /// <inheritdoc cref="AttemptDetails{TInputs}.Id" />
    public AttemptId Id => _row.Id;

    /// <inheritdoc cref="AttemptDetails{TInputs}.Run" />
    public RunId Run => _row.Run;

    /// <inheritdoc cref="AttemptDetails{TInputs}.Job" />
    public JobReference Job => _row.Job;

    /// <inheritdoc cref="AttemptDetails{TInputs}.Version" />
    public ImplementationVersion Version => _row.Version;

    /// <inheritdoc cref="AttemptDetails{TInputs}.StartedAt" />
    public DateTimeOffset StartedAt => _row.StartedAt;

    /// <inheritdoc cref="AttemptDetails{TInputs}.EndedAt" />
    public DateTimeOffset? EndedAt => _row.EndedAt;

    /// <inheritdoc cref="AttemptDetails{TInputs}.Ending" />
    public AttemptEnding? Ending => _row.Ending;

    /// <inheritdoc cref="AttemptDetails{TInputs}.Error" />
    public string? Error => _row.Error;

    /// <inheritdoc cref="AttemptDetails{TInputs}.Reasons" />
    public StaleReasons Reasons => _row.Reasons;

    /// <inheritdoc cref="AttemptDetails{TInputs}.Changes" />
    public IReadOnlyList<InputChange> Changes => _row.Changes;

    /// <inheritdoc cref="AttemptDetails{TInputs}.ErrorDetails" />
    public string? ErrorDetails => _row.ErrorDetails;

    /// <inheritdoc />
    public override string ToString() => $"{Job}: {Ending?.ToString() ?? "Running"}";
}

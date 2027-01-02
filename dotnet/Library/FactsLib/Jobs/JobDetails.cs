namespace FactsLib;

/// <summary>
/// A job as <see cref="JobStatus{TInputs}" />, with what changed and what it waits for. It can be read until the query
/// result or the engine is disposed.
/// </summary>
public readonly struct JobDetails<TInputs> where TInputs : notnull
{
    private readonly JobRow _row;

    internal JobDetails(JobRow row)
    {
        _row = row;
    }

    /// <summary>
    /// What the job reads. Only the key of the anchor can be read, and reading anything else is an error.
    /// </summary>
    public Inputs<TInputs> Inputs => _row.GetInputs<TInputs>();

    /// <summary>Names the job.</summary>
    public JobReference Job => _row.Job;

    /// <summary>Every state that the job is in.</summary>
    public JobStates State => _row.States;

    /// <summary>
    /// Why the job must run. There are none if it need not, or must only run because a fact that it needs is missing.
    /// </summary>
    public StaleReasons Reasons => _row.Reasons;

    /// <summary>Why the latest attempt failed, or null if it did not.</summary>
    public string? Error => _row.Error;

    /// <summary>What differs from what the job read in its latest attempt. Empty if it never ran.</summary>
    /// <remarks>
    /// A lookup that finds several facts where there should be one reads none of them. If it found nothing
    /// before, <see cref="StaleReasons.InputsChanged" /> is set without a change here.
    /// </remarks>
    public IReadOnlyList<InputChange> Changes => _row.Changes;

    /// <summary>The facts that the job needs and that do not exist.</summary>
    public IReadOnlyList<MissingInput> MissingInputs => _row.MissingInputs;

    /// <summary>
    /// The jobs that must or may run first, because they output what this one reads. Only those that it reads from
    /// directly are here. So there can be none for a job that is <see cref="JobStates.BlockedByJobAbove" />, if it
    /// waits for jobs that might add a fact.
    /// </summary>
    public IReadOnlyList<JobReference> JobsAbove => _row.JobsAbove;

    /// <summary>More about <see cref="Error" />, such as a stack trace, or null if there is nothing.</summary>
    public string? ErrorDetails => _row.ErrorDetails;

    /// <inheritdoc />
    public override string ToString() => $"{Job}: {State}";
}

/// <inheritdoc cref="JobDetails{TInputs}" />
public readonly struct JobDetails
{
    private readonly JobRow _row;

    internal JobDetails(JobRow row)
    {
        _row = row;
    }

    /// <inheritdoc cref="JobDetails{TInputs}.Job" />
    public JobReference Job => _row.Job;

    /// <inheritdoc cref="JobDetails{TInputs}.State" />
    public JobStates State => _row.States;

    /// <inheritdoc cref="JobDetails{TInputs}.Reasons" />
    public StaleReasons Reasons => _row.Reasons;

    /// <inheritdoc cref="JobDetails{TInputs}.Error" />
    public string? Error => _row.Error;

    /// <inheritdoc cref="JobDetails{TInputs}.Changes" />
    public IReadOnlyList<InputChange> Changes => _row.Changes;

    /// <inheritdoc cref="JobDetails{TInputs}.MissingInputs" />
    public IReadOnlyList<MissingInput> MissingInputs => _row.MissingInputs;

    /// <inheritdoc cref="JobDetails{TInputs}.JobsAbove" />
    public IReadOnlyList<JobReference> JobsAbove => _row.JobsAbove;

    /// <inheritdoc cref="JobDetails{TInputs}.ErrorDetails" />
    public string? ErrorDetails => _row.ErrorDetails;

    /// <inheritdoc />
    public override string ToString() => $"{Job}: {State}";
}

namespace FactsLib;

/// <summary>
/// A job as it was when the query started to read. It can be read until the query result or the engine is disposed.
/// </summary>
public readonly struct JobStatus<TInputs> where TInputs : notnull
{
    private readonly JobRow _row;

    internal JobStatus(JobRow row)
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

    /// <inheritdoc />
    public override string ToString() => $"{Job}: {State}";
}

/// <inheritdoc cref="JobStatus{TInputs}" />
public readonly struct JobStatus
{
    private readonly JobRow _row;

    internal JobStatus(JobRow row)
    {
        _row = row;
    }

    /// <inheritdoc cref="JobStatus{TInputs}.Job" />
    public JobReference Job => _row.Job;

    /// <inheritdoc cref="JobStatus{TInputs}.State" />
    public JobStates State => _row.States;

    /// <inheritdoc cref="JobStatus{TInputs}.Reasons" />
    public StaleReasons Reasons => _row.Reasons;

    /// <inheritdoc cref="JobStatus{TInputs}.Error" />
    public string? Error => _row.Error;

    /// <inheritdoc />
    public override string ToString() => $"{Job}: {State}";
}

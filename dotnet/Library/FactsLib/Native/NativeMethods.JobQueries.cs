using System.Runtime.InteropServices;

namespace FactsLib.Native;

internal static unsafe partial class NativeMethods
{
    /// <summary>Selects the jobs of every rule.</summary>
    internal static readonly NativeRuleId AllRules = new(uint.MaxValue);

    [LibraryImport(Library, EntryPoint = "facts_query_jobs")]
    internal static partial FactsErrorCode QueryJobs(
        PartitionHandle partition,
        NativeRuleId rule,
        FactsJobStates states,
        nint filter,
        out nint query,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_job_details")]
    internal static partial FactsErrorCode QueryJobDetails(
        PartitionHandle partition,
        NativeRuleId rule,
        FactsJobStates states,
        nint filter,
        out nint query,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_next_jobs")]
    internal static partial FactsErrorCode QueryNextJobs(
        QueryHandle query,
        uint maxRows,
        NativeCancel cancel,
        out JobPageHandle page,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_job_page_count")]
    internal static partial FactsErrorCode JobPageCount(JobPageHandle page, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_job_page_facts")]
    internal static partial FactsErrorCode JobPageFacts(JobPageHandle page, out nint facts);

    [LibraryImport(Library, EntryPoint = "facts_job_page_free")]
    internal static partial void JobPageFree(nint page);

    [LibraryImport(Library, EntryPoint = "facts_get_job")]
    internal static partial FactsErrorCode GetJob(
        JobPageHandle page,
        uint index,
        out NativeJob job);

    [LibraryImport(Library, EntryPoint = "facts_get_job_change")]
    internal static partial FactsErrorCode GetJobChange(
        JobPageHandle page,
        uint job,
        uint index,
        out NativeInputChange change);

    [LibraryImport(Library, EntryPoint = "facts_get_missing_input")]
    internal static partial FactsErrorCode GetMissingInput(
        JobPageHandle page,
        uint job,
        uint index,
        out NativeMissingInput input);

    [LibraryImport(Library, EntryPoint = "facts_get_fact_without_match")]
    internal static partial FactsErrorCode GetFactWithoutMatch(
        JobPageHandle page,
        uint job,
        uint missingInput,
        uint index,
        out NativeRow fact);

    [LibraryImport(Library, EntryPoint = "facts_get_job_above")]
    internal static partial FactsErrorCode GetJobAbove(
        JobPageHandle page,
        uint job,
        uint index,
        out NativeJobReference above);

    [LibraryImport(Library, EntryPoint = "facts_query_attempts")]
    internal static partial FactsErrorCode QueryAttempts(
        PartitionHandle partition,
        NativeRuleId rule,
        nint filter,
        out nint query,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_attempt_details")]
    internal static partial FactsErrorCode QueryAttemptDetails(
        PartitionHandle partition,
        NativeRuleId rule,
        nint filter,
        out nint query,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_run_attempts")]
    internal static partial FactsErrorCode QueryRunAttempts(
        PartitionHandle partition,
        RunId run,
        out nint query,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_run_attempt_details")]
    internal static partial FactsErrorCode QueryRunAttemptDetails(
        PartitionHandle partition,
        RunId run,
        out nint query,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_next_attempts")]
    internal static partial FactsErrorCode QueryNextAttempts(
        QueryHandle query,
        uint maxRows,
        NativeCancel cancel,
        out AttemptPageHandle page,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_attempt_page_count")]
    internal static partial FactsErrorCode AttemptPageCount(AttemptPageHandle page, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_attempt_page_facts")]
    internal static partial FactsErrorCode AttemptPageFacts(AttemptPageHandle page, out nint facts);

    [LibraryImport(Library, EntryPoint = "facts_attempt_page_free")]
    internal static partial void AttemptPageFree(nint page);

    [LibraryImport(Library, EntryPoint = "facts_get_attempt")]
    internal static partial FactsErrorCode GetAttempt(
        AttemptPageHandle page,
        uint index,
        out NativeAttemptRecord attempt);

    [LibraryImport(Library, EntryPoint = "facts_get_attempt_change")]
    internal static partial FactsErrorCode GetAttemptChange(
        AttemptPageHandle page,
        uint attempt,
        uint index,
        out NativeInputChange change);

    [LibraryImport(Library, EntryPoint = "facts_query_runs")]
    internal static partial FactsErrorCode QueryRuns(
        PartitionHandle partition,
        out nint query,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_next_runs")]
    internal static partial FactsErrorCode QueryNextRuns(
        QueryHandle query,
        uint maxRows,
        NativeCancel cancel,
        out RunPageHandle page,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_run_page_count")]
    internal static partial FactsErrorCode RunPageCount(RunPageHandle page, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_run_page_free")]
    internal static partial void RunPageFree(nint page);

    [LibraryImport(Library, EntryPoint = "facts_get_run")]
    internal static partial FactsErrorCode GetRun(
        RunPageHandle page,
        uint index,
        out NativeRunRecord run);

    /// <param name="partition">The partition to read.</param>
    /// <param name="key">A batch with only the key of a fact.</param>
    /// <param name="cancel">Stops the call.</param>
    /// <param name="lineage">Invalid if there is no such fact.</param>
    /// <param name="error">What went wrong.</param>
    [LibraryImport(Library, EntryPoint = "facts_query_lineage")]
    internal static partial FactsErrorCode QueryLineage(
        PartitionHandle partition,
        KeyBatch key,
        NativeCancel cancel,
        out LineageHandle lineage,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_lineage_fact_count")]
    internal static partial FactsErrorCode LineageFactCount(LineageHandle lineage, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_lineage_job_count")]
    internal static partial FactsErrorCode LineageJobCount(LineageHandle lineage, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_lineage_facts")]
    internal static partial FactsErrorCode LineageFacts(LineageHandle lineage, out nint facts);

    [LibraryImport(Library, EntryPoint = "facts_lineage_free")]
    internal static partial void LineageFree(nint lineage);

    [LibraryImport(Library, EntryPoint = "facts_get_lineage_fact")]
    internal static partial FactsErrorCode GetLineageFact(
        LineageHandle lineage,
        uint index,
        out NativeLineageFact fact);

    [LibraryImport(Library, EntryPoint = "facts_get_lineage_job")]
    internal static partial FactsErrorCode GetLineageJob(
        LineageHandle lineage,
        uint index,
        out NativeLineageJob job);

    [LibraryImport(Library, EntryPoint = "facts_get_lineage_read")]
    internal static partial FactsErrorCode GetLineageRead(
        LineageHandle lineage,
        uint job,
        uint index,
        out NativeLineageRead read);

    [LibraryImport(Library, EntryPoint = "facts_get_lineage_read_fact")]
    internal static partial FactsErrorCode GetLineageReadFact(
        LineageHandle lineage,
        uint job,
        uint read,
        uint index,
        out uint fact);
}

[Flags]
internal enum FactsJobStates : uint
{
    None = 0,
    UpToDate = 1,
    PotentiallyAffected = 2,
    Stale = 4,
    Failed = 8,
    BlockedByMissingFact = 16,
    BlockedByJobAbove = 32,
}

[Flags]
internal enum FactsStaleReasons : uint
{
    None = 0,
    NeverRan = 1,
    InputsChanged = 2,
    ImplementationVersionChanged = 4,
    LatestAttemptNotAccepted = 8,
    RerunRequested = 16,
}

internal enum FactsAttemptEnding : uint
{
    Running = 0,
    Accepted = 1,
    Rejected = 2,
    Failed = 3,
    Cancelled = 4,
    Interrupted = 5,
}

internal enum FactsRunEnding : uint
{
    Open = 0,
    Finished = 1,
    Cancelled = 2,
    Interrupted = 3,
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeJob
{
    internal NativeJobReference Job;
    internal FactsJobStates States;
    internal FactsStaleReasons Reasons;
    internal NativeText Error;
    internal NativeText ErrorDetails;
    internal uint ChangeCount;
    internal uint MissingInputCount;
    internal uint JobAboveCount;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeInputChange
{
    internal NativeInputId Input;
    internal NativeBool HasBefore;
    internal NativeRow Before;
    internal NativeBool HasAfter;
    internal NativeRow After;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeMissingInput
{
    internal NativeInputId Input;
    internal uint FactWithoutMatchCount;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeAttemptRecord
{
    internal AttemptId Id;
    internal RunId Run;
    internal NativeJobReference Job;
    internal NativeImplementationVersion Version;
    internal NativeTimestamp StartedAt;
    internal NativeTimestamp EndedAt;
    internal FactsAttemptEnding Ending;
    internal NativeText Error;
    internal NativeText ErrorDetails;
    internal FactsStaleReasons Reasons;
    internal uint ChangeCount;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeRunRecord
{
    internal RunId Id;
    internal NativeTimestamp StartedAt;
    internal NativeTimestamp EndedAt;
    internal FactsRunEnding Ending;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeLineageFact
{
    internal NativeRow Fact;
    internal NativeBool IsManual;
    internal NativeBool HasJob;
    internal uint Job;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeLineageJob
{
    internal NativeJobReference Job;
    internal AttemptId Attempt;
    internal uint ReadCount;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeLineageRead
{
    internal NativeInputId Input;
    internal uint FactCount;
}

using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace FactsLib.Native;

internal static unsafe partial class NativeMethods
{
    internal const uint PartitionKeyKind = uint.MaxValue - 1;

    [LibraryImport(Library, EntryPoint = "facts_schema_create")]
    internal static partial FactsErrorCode SchemaCreate(out nint schema, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_schema_free")]
    internal static partial void SchemaFree(nint schema);

    [LibraryImport(Library, EntryPoint = "facts_schema_add_input_folder")]
    internal static partial FactsErrorCode SchemaAddInputFolder(
        nint schema,
        NativeText name,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_schema_add_kind")]
    internal static partial FactsErrorCode SchemaAddKind(
        nint schema,
        NativeText name,
        out uint kind,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_schema_add_property")]
    internal static partial FactsErrorCode SchemaAddProperty(
        nint schema,
        uint kind,
        NativeText name,
        FactsType type,
        FactsKeep keep,
        uint flags,
        out uint property,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_schema_add_rule")]
    internal static partial FactsErrorCode SchemaAddRule(
        nint schema,
        NativeText name,
        uint implementationVersion,
        out uint rule,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_rule_add_output")]
    internal static partial FactsErrorCode RuleAddOutput(
        nint schema,
        uint rule,
        uint kind,
        FactsCardinality cardinality,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_rule_add_input")]
    internal static partial FactsErrorCode RuleAddInput(
        nint schema,
        uint rule,
        NativeText name,
        uint kind,
        FactsInputRole role,
        out uint input,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_rule_count")]
    internal static partial FactsErrorCode RuleCount(EngineHandle engine, out uint count, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_rule_at")]
    internal static partial FactsErrorCode RuleAt(
        EngineHandle engine,
        uint position,
        out uint rule,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_open")]
    internal static partial FactsErrorCode Open(
        in NativeOpenOptions options,
        nint schema,
        out EngineHandle engine,
        out uint needsMigrate,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_close")]
    internal static partial FactsErrorCode Close(nint engine, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_migrate")]
    internal static partial FactsErrorCode Migrate(EngineHandle engine, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_kind_id")]
    internal static partial FactsErrorCode KindId(
        EngineHandle engine,
        NativeText name,
        out uint kind,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_property_id")]
    internal static partial FactsErrorCode PropertyId(
        EngineHandle engine,
        uint kind,
        NativeText name,
        out uint property,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_cancel_create")]
    internal static partial FactsErrorCode CancelCreate(out NativeCancel cancel, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_cancel")]
    internal static partial FactsErrorCode Cancel(NativeCancel cancel, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_cancel_close")]
    internal static partial FactsErrorCode CancelClose(NativeCancel cancel, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_partition_open")]
    internal static partial FactsErrorCode PartitionOpen(
        EngineHandle engine,
        nint key,
        FactsPartitionMode mode,
        NativeText* folders,
        uint folderCount,
        out PartitionHandle partition,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_partition_close")]
    internal static partial FactsErrorCode PartitionClose(nint partition, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_file")]
    internal static partial FactsErrorCode InputFile(
        PartitionHandle partition,
        NativeText folder,
        NativeText path,
        uint alwaysHash,
        NativeCancel cancel,
        out NativeFile file,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_hash")]
    internal static partial FactsErrorCode Hash(NativeText bytes, out NativeHash hash);

    [LibraryImport(Library, EntryPoint = "facts_hasher_create")]
    internal static partial FactsErrorCode HasherCreate(out NativeHasher hasher, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_hasher_update")]
    internal static partial FactsErrorCode HasherUpdate(
        NativeHasher hasher,
        NativeText bytes,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_hasher_finish")]
    internal static partial FactsErrorCode HasherFinish(
        NativeHasher hasher,
        out NativeHash hash,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_hasher_close")]
    internal static partial FactsErrorCode HasherClose(NativeHasher hasher, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_create")]
    internal static partial FactsErrorCode BatchCreate(
        EngineHandle engine,
        out nint batch,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_add")]
    internal static partial FactsErrorCode BatchAdd(
        nint batch,
        uint kind,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_set_integer")]
    internal static partial FactsErrorCode BatchSetInteger(
        nint batch,
        uint property,
        long value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_set_timestamp")]
    internal static partial FactsErrorCode BatchSetTimestamp(
        nint batch,
        uint property,
        NativeTimestamp value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_set_text")]
    internal static partial FactsErrorCode BatchSetText(
        nint batch,
        uint property,
        NativeText value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_set_hash")]
    internal static partial FactsErrorCode BatchSetHash(
        nint batch,
        uint property,
        in NativeHash value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_set_fingerprint")]
    internal static partial FactsErrorCode BatchSetFingerprint(
        nint batch,
        uint property,
        NativeText value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_set_file")]
    internal static partial FactsErrorCode BatchSetFile(
        nint batch,
        uint property,
        NativeText folder,
        NativeText path,
        in NativeFile file,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_clear")]
    internal static partial void BatchClear(nint batch);

    [LibraryImport(Library, EntryPoint = "facts_batch_free")]
    internal static partial void BatchFree(nint batch);

    [LibraryImport(Library, EntryPoint = "facts_change_set_create")]
    internal static partial FactsErrorCode ChangeSetCreate(
        PartitionHandle partition,
        out nint changes,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_change_set_record")]
    internal static partial FactsErrorCode ChangeSetRecord(
        nint changes,
        nint facts,
        NativeText note,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_change_set_retract")]
    internal static partial FactsErrorCode ChangeSetRetract(
        nint changes,
        nint keys,
        NativeText note,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_change_set_rescan")]
    internal static partial FactsErrorCode ChangeSetRescan(
        nint changes,
        uint kind,
        nint facts,
        NativeText note,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_change_set_save")]
    internal static partial FactsErrorCode ChangeSetSave(
        nint changes,
        NativeCancel cancel,
        out NativeChanges counts,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_change_set_free")]
    internal static partial void ChangeSetFree(nint changes);

    [LibraryImport(Library, EntryPoint = "facts_filter_create")]
    internal static partial FactsErrorCode FilterCreate(
        EngineHandle engine,
        uint kind,
        out nint filter,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_integer")]
    internal static partial FactsErrorCode FilterInteger(
        nint filter,
        uint property,
        long value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_timestamp")]
    internal static partial FactsErrorCode FilterTimestamp(
        nint filter,
        uint property,
        NativeTimestamp value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_text")]
    internal static partial FactsErrorCode FilterText(
        nint filter,
        uint property,
        NativeText value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_hash")]
    internal static partial FactsErrorCode FilterHash(
        nint filter,
        uint property,
        in NativeHash value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_fingerprint")]
    internal static partial FactsErrorCode FilterFingerprint(
        nint filter,
        uint property,
        NativeText value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_missing")]
    internal static partial FactsErrorCode FilterMissing(
        nint filter,
        uint property,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_and")]
    internal static partial FactsErrorCode FilterAnd(
        nint filter,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_or")]
    internal static partial FactsErrorCode FilterOr(
        nint filter,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_free")]
    internal static partial void FilterFree(nint filter);

    [LibraryImport(Library, EntryPoint = "facts_query_current")]
    internal static partial FactsErrorCode QueryCurrent(
        PartitionHandle partition,
        uint kind,
        nint filter,
        out QueryHandle query,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_next")]
    internal static partial FactsErrorCode QueryNext(
        QueryHandle query,
        uint maxRows,
        NativeCancel cancel,
        out nint data,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_close")]
    internal static partial FactsErrorCode QueryClose(nint query, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_row_count")]
    internal static partial FactsErrorCode RowCount(nint data, uint rowSet, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_get_integer")]
    internal static partial FactsErrorCode GetInteger(
        nint data,
        uint rowSet,
        uint property,
        uint row,
        out long value,
        out uint present);

    [LibraryImport(Library, EntryPoint = "facts_get_timestamp")]
    internal static partial FactsErrorCode GetTimestamp(
        nint data,
        uint rowSet,
        uint property,
        uint row,
        out NativeTimestamp value,
        out uint present);

    [LibraryImport(Library, EntryPoint = "facts_get_text")]
    internal static partial FactsErrorCode GetText(
        nint data,
        uint rowSet,
        uint property,
        uint row,
        out NativeText value,
        out uint present);

    [LibraryImport(Library, EntryPoint = "facts_get_hash")]
    internal static partial FactsErrorCode GetHash(
        nint data,
        uint rowSet,
        uint property,
        uint row,
        out NativeHash value,
        out uint present);

    [LibraryImport(Library, EntryPoint = "facts_get_fingerprint")]
    internal static partial FactsErrorCode GetFingerprint(
        nint data,
        uint rowSet,
        uint property,
        uint row,
        out NativeText value,
        out uint present);

    [LibraryImport(Library, EntryPoint = "facts_get_file")]
    internal static partial FactsErrorCode GetFile(
        nint data,
        uint rowSet,
        uint property,
        uint row,
        out NativeText folder,
        out NativeText path,
        out NativeText fullPath,
        out NativeFile file,
        out uint present);

    [LibraryImport(Library, EntryPoint = "facts_run_start")]
    internal static partial FactsErrorCode RunStart(
        PartitionHandle partition,
        out RunHandle run,
        out RunId id,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_run_finish")]
    internal static partial FactsErrorCode RunFinish(RunHandle run, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_run_close")]
    internal static partial FactsErrorCode RunClose(nint run, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_frontier_open")]
    internal static partial FactsErrorCode FrontierOpen(
        RunHandle run,
        uint rule,
        nint options,
        NativeCancel cancel,
        out FrontierHandle frontier,
        out NativeJobCounts counts,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_frontier_claim")]
    internal static partial FactsErrorCode FrontierClaim(
        FrontierHandle frontier,
        uint maxJobs,
        NativeCancel cancel,
        out ChunkHandle chunk,
        out nint data,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_frontier_close")]
    internal static partial FactsErrorCode FrontierClose(nint frontier, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_complete")]
    internal static partial FactsErrorCode Complete(
        ChunkHandle chunk,
        AttemptId attempt,
        nint facts,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_fail")]
    internal static partial FactsErrorCode Fail(
        ChunkHandle chunk,
        AttemptId attempt,
        NativeText message,
        NativeText details,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_chunk_finish")]
    internal static partial FactsErrorCode ChunkFinish(
        ChunkHandle chunk,
        uint cancelled,
        out NativeChunkCounts counts,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_chunk_finish")]
    internal static partial FactsErrorCode ChunkClose(
        nint chunk,
        uint cancelled,
        out NativeChunkCounts counts,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_job_count")]
    internal static partial FactsErrorCode JobCount(nint data, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_job_attempt")]
    internal static partial FactsErrorCode JobAttempt(
        nint data,
        uint job,
        out AttemptId attempt,
        out NativeText folder);

    [LibraryImport(Library, EntryPoint = "facts_input_row")]
    internal static partial FactsErrorCode InputRow(
        nint data,
        uint job,
        uint input,
        uint index,
        out uint rowSet,
        out uint row);

    [LibraryImport(Library, EntryPoint = "facts_data_free")]
    internal static partial void DataFree(nint data);
}

internal enum FactsOpenMode : uint
{
    OpenOrCreate = 0,
    OpenExisting = 1,
}

internal enum FactsPartitionMode : uint
{
    Open = 0,
    Create = 1,
    OpenOrCreate = 2,
}

internal enum FactsType : uint
{
    Integer = 1,
    Timestamp = 2,
    Boolean = 3,
    Text = 4,
    Bytes = 5,
    File = 6,
}

internal enum FactsKeep : uint
{
    Value = 0,
    Fingerprint = 1,
    Hash = 2,
}

[Flags]
internal enum FactsPropertyFlags : uint
{
    None = 0,
    Key = 1,
    Optional = 2,
}

internal enum FactsCardinality : uint
{
    One = 1,
    Optional = 2,
    Many = 3,
}

internal enum FactsInputRole : uint
{
    Anchor = 1,
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeOpenOptions
{
    internal NativeText Path;
    internal NativeText Password;
    internal NativeText Vfs;
    internal FactsOpenMode Mode;
    internal uint BusyTimeoutMs;
}

[StructLayout(LayoutKind.Sequential)]
internal readonly struct NativeCancel
{
    internal readonly ulong Id;
}

[StructLayout(LayoutKind.Sequential)]
internal readonly struct NativeHasher
{
    internal readonly ulong Id;
}

[StructLayout(LayoutKind.Sequential)]
internal readonly struct NativeTimestamp
{
    internal readonly long Ticks;

    internal NativeTimestamp(long ticks) => Ticks = ticks;
}

[InlineArray(32)]
internal struct NativeHashBytes
{
    private byte _first;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeHash
{
    internal NativeHashBytes Bytes;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeFile
{
    internal long Size;
    internal NativeTimestamp ModifiedAt;
    internal NativeHash Hash;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeChanges
{
    internal uint Added;
    internal uint Changed;
    internal uint Retracted;
    internal uint Unchanged;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeJobCounts
{
    internal uint ToRun;
    internal uint Unchanged;
    internal uint Blocked;
    internal uint FailedBefore;
    internal uint UpToDate;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeChunkCounts
{
    internal uint Accepted;
    internal uint Rejected;
    internal uint Failed;
    internal uint Cancelled;
}

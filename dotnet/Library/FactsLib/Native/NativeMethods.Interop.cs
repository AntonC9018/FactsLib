using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace FactsLib.Native;

internal static unsafe partial class NativeMethods
{
    internal static readonly NativeKindId PartitionKeyKind = new(uint.MaxValue - 1);

    [LibraryImport(Library, EntryPoint = "facts_schema_create")]
    internal static partial FactsErrorCode SchemaCreate(out nint schema, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_schema_free")]
    internal static partial void SchemaFree(nint schema);

    [LibraryImport(Library, EntryPoint = "facts_schema_add_input_folder")]
    internal static partial FactsErrorCode SchemaAddInputFolder(
        nint schema,
        NativeText name,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_schema_add_output_folder")]
    internal static partial FactsErrorCode SchemaAddOutputFolder(
        nint schema,
        NativeText name,
        out NativeOutputFolderId folder,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_schema_add_published_file")]
    internal static partial FactsErrorCode SchemaAddPublishedFile(
        nint schema,
        NativeOutputFolderId folder,
        NativeKindId kind,
        NativePropertyId property,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_schema_add_kind")]
    internal static partial FactsErrorCode SchemaAddKind(
        nint schema,
        NativeText name,
        out NativeKindId kind,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_schema_add_property")]
    internal static partial FactsErrorCode SchemaAddProperty(
        nint schema,
        NativeKindId kind,
        in NativePropertyDeclaration declaration,
        out NativePropertyId property,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_schema_add_rule")]
    internal static partial FactsErrorCode SchemaAddRule(
        nint schema,
        in NativeRuleDeclaration declaration,
        out NativeRuleId rule,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_rule_add_output")]
    internal static partial FactsErrorCode RuleAddOutput(
        nint schema,
        NativeRuleId rule,
        NativeKindId kind,
        FactsCardinality cardinality,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_rule_add_input")]
    internal static partial FactsErrorCode RuleAddInput(
        nint schema,
        NativeRuleId rule,
        in NativeInputDeclaration declaration,
        out NativeInputId input,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_invalidated_when_any_of_these_change")]
    internal static partial FactsErrorCode InputInvalidatedWhenAnyOfTheseChange(
        nint schema,
        NativeInputId input,
        NativePropertyIds properties,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_invalidated_only_by_existence")]
    internal static partial FactsErrorCode InputInvalidatedOnlyByExistence(
        nint schema,
        NativeInputId input,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_where_input")]
    internal static partial FactsErrorCode InputWhereInput(
        nint schema,
        in NativeCondition condition,
        NativeInputId sourceInput,
        NativePropertyId sourceProperty,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_where_missing")]
    internal static partial FactsErrorCode InputWhereMissing(
        nint schema,
        in NativeCondition condition,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_where_earlier_missing")]
    internal static partial FactsErrorCode InputWhereEarlierMissing(
        nint schema,
        NativeInputId input,
        NativeInputId sourceInput,
        NativePropertyId sourceProperty,
        FactsComparison comparison,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_where_integer")]
    internal static partial FactsErrorCode InputWhereInteger(
        nint schema,
        in NativeCondition condition,
        long value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_where_timestamp")]
    internal static partial FactsErrorCode InputWhereTimestamp(
        nint schema,
        in NativeCondition condition,
        NativeTimestamp value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_where_text")]
    internal static partial FactsErrorCode InputWhereText(
        nint schema,
        in NativeCondition condition,
        NativeText value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_where_hash")]
    internal static partial FactsErrorCode InputWhereHash(
        nint schema,
        in NativeCondition condition,
        in NativeHash value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_where_fingerprint")]
    internal static partial FactsErrorCode InputWhereFingerprint(
        nint schema,
        in NativeCondition condition,
        NativeText value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_match")]
    internal static partial FactsErrorCode InputMatch(
        nint schema,
        NativeInputId input,
        in NativeMatch match,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_pick")]
    internal static partial FactsErrorCode InputPick(
        nint schema,
        NativeInputId input,
        FactsPickOrder order,
        NativePropertyId property,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_blocked_if")]
    internal static partial FactsErrorCode InputBlockedIf(
        nint schema,
        NativeInputId input,
        FactsBlockedIf condition,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_blocked_by")]
    internal static partial FactsErrorCode InputBlockedBy(
        nint schema,
        NativeInputId input,
        FactsBlockingJobs jobs,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_rule_count")]
    internal static partial FactsErrorCode RuleCount(EngineHandle engine, out uint count, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_rule_at")]
    internal static partial FactsErrorCode RuleAt(
        EngineHandle engine,
        uint position,
        out NativeRuleId rule,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_open")]
    internal static partial FactsErrorCode Open(
        in NativeOpenOptions options,
        nint schema,
        out EngineHandle engine,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_get_need")]
    internal static partial FactsErrorCode GetNeed(
        EngineHandle engine,
        out FactsNeed need,
        out NativeText folder,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_use_files_folder")]
    internal static partial FactsErrorCode UseFilesFolder(
        EngineHandle engine,
        NativeText folder,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_create_files_folder")]
    internal static partial FactsErrorCode CreateFilesFolder(EngineHandle engine, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_delete_unused_files")]
    internal static partial FactsErrorCode DeleteUnusedFiles(
        EngineHandle engine,
        NativeCancel cancel,
        out DeletedFilesHandle result,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_deleted_file_counts")]
    internal static partial FactsErrorCode DeletedFileCounts(
        DeletedFilesHandle result,
        out NativeDeletedFileCounts counts);

    [LibraryImport(Library, EntryPoint = "facts_get_not_deleted_file")]
    internal static partial FactsErrorCode GetNotDeletedFile(
        DeletedFilesHandle result,
        uint index,
        out NativeNotDeletedFile file);

    [LibraryImport(Library, EntryPoint = "facts_deleted_files_free")]
    internal static partial void DeletedFilesFree(nint result);

    [LibraryImport(Library, EntryPoint = "facts_close")]
    internal static partial FactsErrorCode Close(nint engine, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_migrate")]
    internal static partial FactsErrorCode Migrate(EngineHandle engine, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_kind_id")]
    internal static partial FactsErrorCode KindId(
        EngineHandle engine,
        NativeText name,
        out NativeKindId kind,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_property_id")]
    internal static partial FactsErrorCode PropertyId(
        EngineHandle engine,
        NativeKindId kind,
        NativeText name,
        out NativePropertyId property,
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
        NativeTexts inputFolders,
        NativeTexts outputFolders,
        out PartitionHandle partition,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_partition_close")]
    internal static partial FactsErrorCode PartitionClose(nint partition, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_input_file")]
    internal static partial FactsErrorCode InputFile(
        PartitionHandle partition,
        NativeText folder,
        NativeText path,
        in NativeInputFileOptions options,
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
        NativeKindId kind,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_set_integer")]
    internal static partial FactsErrorCode BatchSetInteger(
        nint batch,
        NativePropertyId property,
        long value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_set_timestamp")]
    internal static partial FactsErrorCode BatchSetTimestamp(
        nint batch,
        NativePropertyId property,
        NativeTimestamp value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_set_text")]
    internal static partial FactsErrorCode BatchSetText(
        nint batch,
        NativePropertyId property,
        NativeText value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_set_hash")]
    internal static partial FactsErrorCode BatchSetHash(
        nint batch,
        NativePropertyId property,
        in NativeHash value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_set_fingerprint")]
    internal static partial FactsErrorCode BatchSetFingerprint(
        nint batch,
        NativePropertyId property,
        NativeText value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_batch_set_file")]
    internal static partial FactsErrorCode BatchSetFile(
        nint batch,
        NativePropertyId property,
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
        NativeKindId kind,
        nint facts,
        NativeText note,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_change_set_add_manual_entries")]
    internal static partial FactsErrorCode ChangeSetAddManualEntries(
        nint changes,
        nint facts,
        NativeText note,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_change_set_withdraw_manual_entries")]
    internal static partial FactsErrorCode ChangeSetWithdrawManualEntries(
        nint changes,
        nint keys,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_change_set_request_rerun")]
    internal static partial FactsErrorCode ChangeSetRequestRerun(
        nint changes,
        NativeRuleId rule,
        nint keys,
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
        NativeKindId kind,
        out nint filter,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_integer")]
    internal static partial FactsErrorCode FilterInteger(
        nint filter,
        NativePropertyId property,
        long value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_timestamp")]
    internal static partial FactsErrorCode FilterTimestamp(
        nint filter,
        NativePropertyId property,
        NativeTimestamp value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_text")]
    internal static partial FactsErrorCode FilterText(
        nint filter,
        NativePropertyId property,
        NativeText value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_hash")]
    internal static partial FactsErrorCode FilterHash(
        nint filter,
        NativePropertyId property,
        in NativeHash value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_fingerprint")]
    internal static partial FactsErrorCode FilterFingerprint(
        nint filter,
        NativePropertyId property,
        NativeText value,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_missing")]
    internal static partial FactsErrorCode FilterMissing(
        nint filter,
        NativePropertyId property,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_and")]
    internal static partial FactsErrorCode FilterAnd(
        nint filter,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_or")]
    internal static partial FactsErrorCode FilterOr(
        nint filter,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_not")]
    internal static partial FactsErrorCode FilterNot(
        nint filter,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_filter_free")]
    internal static partial void FilterFree(nint filter);

    [LibraryImport(Library, EntryPoint = "facts_query_current")]
    internal static partial FactsErrorCode QueryCurrent(
        PartitionHandle partition,
        NativeKindId kind,
        nint filter,
        out nint query,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_manual_entries")]
    internal static partial FactsErrorCode QueryManualEntries(
        PartitionHandle partition,
        NativeKindId kind,
        nint filter,
        out nint query,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_outdated_manual_entries")]
    internal static partial FactsErrorCode QueryOutdatedManualEntries(
        PartitionHandle partition,
        NativeKindId kind,
        nint filter,
        out nint query,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_collisions")]
    internal static partial FactsErrorCode QueryCollisions(
        PartitionHandle partition,
        NativeKindId kind,
        nint filter,
        out nint query,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_changed_files")]
    internal static partial FactsErrorCode QueryChangedFiles(
        PartitionHandle partition,
        in NativeChangedFilesOptions options,
        out nint query,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_publish")]
    internal static partial FactsErrorCode Publish(
        PartitionHandle partition,
        NativeOutputFolderId folder,
        in NativePublishOptions options,
        NativeCancel cancel,
        out PublishResultHandle result,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_published_file_count")]
    internal static partial FactsErrorCode PublishedFileCount(PublishResultHandle result, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_get_published_file")]
    internal static partial FactsErrorCode GetPublishedFile(
        PublishResultHandle result,
        uint index,
        out NativePublishedFile file);

    [LibraryImport(Library, EntryPoint = "facts_get_published_fact")]
    internal static partial FactsErrorCode GetPublishedFact(
        PublishResultHandle result,
        uint index,
        uint factIndex,
        out NativeRow row);

    [LibraryImport(Library, EntryPoint = "facts_publish_result_facts")]
    internal static partial FactsErrorCode PublishResultFacts(PublishResultHandle result, out nint data);

    [LibraryImport(Library, EntryPoint = "facts_publish_result_free")]
    internal static partial void PublishResultFree(nint result);

    [LibraryImport(Library, EntryPoint = "facts_query_facts_by_file")]
    internal static partial FactsErrorCode QueryFactsByFile(
        PartitionHandle partition,
        NativeText fullPath,
        out nint query,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_next")]
    internal static partial FactsErrorCode QueryNextFacts(
        QueryHandle query,
        uint maxRows,
        NativeCancel cancel,
        out FactsHandle facts,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_close")]
    internal static partial FactsErrorCode QueryClose(nint query, out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_query_next_manual_entries")]
    internal static partial FactsErrorCode QueryNextManualEntries(
        QueryHandle query,
        uint maxRows,
        NativeCancel cancel,
        out ManualEntryPageHandle page,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_manual_entry_page_count")]
    internal static partial FactsErrorCode ManualEntryPageCount(ManualEntryPageHandle page, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_manual_entry_page_facts")]
    internal static partial FactsErrorCode ManualEntryPageFacts(ManualEntryPageHandle page, out nint facts);

    [LibraryImport(Library, EntryPoint = "facts_manual_entry_page_free")]
    internal static partial void ManualEntryPageFree(nint page);

    [LibraryImport(Library, EntryPoint = "facts_get_manual_entry")]
    internal static partial FactsErrorCode GetManualEntry(
        ManualEntryPageHandle page,
        uint index,
        out NativeManualEntry entry);

    [LibraryImport(Library, EntryPoint = "facts_query_next_outdated_manual_entries")]
    internal static partial FactsErrorCode QueryNextOutdatedManualEntries(
        QueryHandle query,
        uint maxRows,
        NativeCancel cancel,
        out OutdatedManualEntryPageHandle page,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_outdated_manual_entry_page_count")]
    internal static partial FactsErrorCode OutdatedManualEntryPageCount(OutdatedManualEntryPageHandle page, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_outdated_manual_entry_page_facts")]
    internal static partial FactsErrorCode OutdatedManualEntryPageFacts(OutdatedManualEntryPageHandle page, out nint facts);

    [LibraryImport(Library, EntryPoint = "facts_outdated_manual_entry_page_free")]
    internal static partial void OutdatedManualEntryPageFree(nint page);

    [LibraryImport(Library, EntryPoint = "facts_get_outdated_manual_entry")]
    internal static partial FactsErrorCode GetOutdatedManualEntry(
        OutdatedManualEntryPageHandle page,
        uint index,
        out NativeOutdatedManualEntry entry);

    [LibraryImport(Library, EntryPoint = "facts_query_next_collisions")]
    internal static partial FactsErrorCode QueryNextCollisions(
        QueryHandle query,
        uint maxRows,
        NativeCancel cancel,
        out CollisionPageHandle page,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_collision_page_count")]
    internal static partial FactsErrorCode CollisionPageCount(CollisionPageHandle page, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_collision_page_facts")]
    internal static partial FactsErrorCode CollisionPageFacts(CollisionPageHandle page, out nint facts);

    [LibraryImport(Library, EntryPoint = "facts_collision_page_free")]
    internal static partial void CollisionPageFree(nint page);

    [LibraryImport(Library, EntryPoint = "facts_get_collision")]
    internal static partial FactsErrorCode GetCollision(
        CollisionPageHandle page,
        uint index,
        out NativeCollision collision);

    [LibraryImport(Library, EntryPoint = "facts_get_candidate")]
    internal static partial FactsErrorCode GetCandidate(
        CollisionPageHandle page,
        uint collision,
        uint index,
        out NativeCandidate candidate);

    [LibraryImport(Library, EntryPoint = "facts_query_next_changed_files")]
    internal static partial FactsErrorCode QueryNextChangedFiles(
        QueryHandle query,
        uint maxRows,
        NativeCancel cancel,
        out ChangedFilePageHandle page,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_changed_file_page_count")]
    internal static partial FactsErrorCode ChangedFilePageCount(ChangedFilePageHandle page, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_changed_file_page_progress")]
    internal static partial FactsErrorCode ChangedFilePageProgress(
        ChangedFilePageHandle page,
        out NativeFileCheckProgress progress);

    [LibraryImport(Library, EntryPoint = "facts_changed_file_page_facts")]
    internal static partial FactsErrorCode ChangedFilePageFacts(ChangedFilePageHandle page, out nint facts);

    [LibraryImport(Library, EntryPoint = "facts_changed_file_page_free")]
    internal static partial void ChangedFilePageFree(nint page);

    [LibraryImport(Library, EntryPoint = "facts_get_changed_file")]
    internal static partial FactsErrorCode GetChangedFile(
        ChangedFilePageHandle page,
        uint index,
        out NativeChangedFile file);

    [LibraryImport(Library, EntryPoint = "facts_row_set_count")]
    internal static partial FactsErrorCode RowSetCount(nint data, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_row_set_kind")]
    internal static partial FactsErrorCode RowSetKind(nint data, uint rowSet, out NativeKindId kind);

    [LibraryImport(Library, EntryPoint = "facts_row_count")]
    internal static partial FactsErrorCode RowCount(nint data, uint rowSet, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_get_integer")]
    internal static partial FactsErrorCode GetInteger(
        nint data,
        NativeRow row,
        NativePropertyId property,
        out long value,
        [MarshalAs(UnmanagedType.U1)] out bool present);

    [LibraryImport(Library, EntryPoint = "facts_get_timestamp")]
    internal static partial FactsErrorCode GetTimestamp(
        nint data,
        NativeRow row,
        NativePropertyId property,
        out NativeTimestamp value,
        [MarshalAs(UnmanagedType.U1)] out bool present);

    [LibraryImport(Library, EntryPoint = "facts_get_text")]
    internal static partial FactsErrorCode GetText(
        nint data,
        NativeRow row,
        NativePropertyId property,
        out NativeText value,
        [MarshalAs(UnmanagedType.U1)] out bool present);

    [LibraryImport(Library, EntryPoint = "facts_get_hash")]
    internal static partial FactsErrorCode GetHash(
        nint data,
        NativeRow row,
        NativePropertyId property,
        out NativeHash value,
        [MarshalAs(UnmanagedType.U1)] out bool present);

    [LibraryImport(Library, EntryPoint = "facts_get_fingerprint")]
    internal static partial FactsErrorCode GetFingerprint(
        nint data,
        NativeRow row,
        NativePropertyId property,
        out NativeText value,
        [MarshalAs(UnmanagedType.U1)] out bool present);

    [LibraryImport(Library, EntryPoint = "facts_get_file")]
    internal static partial FactsErrorCode GetFile(
        nint data,
        NativeRow row,
        NativePropertyId property,
        out NativeFileValue value,
        [MarshalAs(UnmanagedType.U1)] out bool present);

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
        NativeRuleId rule,
        in NativeFrontierOptions options,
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
        out ClaimedJobsHandle jobs,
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
        [MarshalAs(UnmanagedType.U1)] bool cancelled,
        out NativeChunkCounts counts,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_chunk_finish")]
    internal static partial FactsErrorCode ChunkClose(
        nint chunk,
        [MarshalAs(UnmanagedType.U1)] bool cancelled,
        out NativeChunkCounts counts,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_claimed_jobs_count")]
    internal static partial FactsErrorCode ClaimedJobsCount(ClaimedJobsHandle jobs, out uint count);

    [LibraryImport(Library, EntryPoint = "facts_claimed_jobs_facts")]
    internal static partial FactsErrorCode ClaimedJobsFacts(ClaimedJobsHandle jobs, out nint facts);

    [LibraryImport(Library, EntryPoint = "facts_claimed_jobs_free")]
    internal static partial void ClaimedJobsFree(nint jobs);

    [LibraryImport(Library, EntryPoint = "facts_job_attempt")]
    internal static partial FactsErrorCode JobAttempt(
        ClaimedJobsHandle jobs,
        uint job,
        out AttemptId attempt);

    [LibraryImport(Library, EntryPoint = "facts_change_set_prepare_files")]
    internal static partial FactsErrorCode ChangeSetPrepareFiles(
        nint changes,
        NativeCancel cancel,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_change_set_create_file")]
    internal static partial FactsErrorCode ChangeSetCreateFile(
        nint changes,
        NativeText name,
        out FileWriterHandle writer,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_change_set_copy_file")]
    internal static partial FactsErrorCode ChangeSetCopyFile(
        nint changes,
        in NativeFileValue source,
        NativeText name,
        NativeCancel cancel,
        out FileWriterHandle writer,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_job_create_file")]
    internal static partial FactsErrorCode JobCreateFile(
        ChunkHandle chunk,
        AttemptId attempt,
        NativeText name,
        out FileWriterHandle writer,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_job_copy_file")]
    internal static partial FactsErrorCode JobCopyFile(
        ChunkHandle chunk,
        AttemptId attempt,
        in NativeFileValue source,
        NativeText name,
        NativeCancel cancel,
        out FileWriterHandle writer,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_file_writer_write")]
    internal static partial FactsErrorCode FileWriterWrite(
        FileWriterHandle writer,
        NativeText bytes,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_file_writer_complete")]
    internal static partial FactsErrorCode FileWriterComplete(
        FileWriterHandle writer,
        out NativeFileValue file,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_file_writer_free")]
    internal static partial void FileWriterFree(nint writer);

    [LibraryImport(Library, EntryPoint = "facts_input_count")]
    internal static partial FactsErrorCode InputCount(
        ClaimedJobsHandle jobs,
        uint job,
        NativeInputId input,
        out uint count);

    [LibraryImport(Library, EntryPoint = "facts_input_row")]
    internal static partial FactsErrorCode InputRow(
        ClaimedJobsHandle jobs,
        uint job,
        NativeInputId input,
        uint index,
        out NativeRow row);

    [LibraryImport(Library, EntryPoint = "facts_data_free")]
    internal static partial void DataFree(nint data);
}

internal enum FactsOpenMode : uint
{
    OpenOrCreate = 0,
    OpenExisting = 1,
}

internal enum FactsNeed : uint
{
    Nothing = 0,
    Migration = 1,
    FilesFolder = 2,
}

internal enum FactsFileSource : uint
{
    Input = 0,
    Job = 1,
    ChangeSet = 2,
}

[Flags]
internal enum FactsFileFlags : uint
{
    None = 0,
    HashAgain = 1,
}

internal enum FactsFileHashing : uint
{
    IfSizeOrTimeChanged = 0,
    Always = 1,
}

internal enum FactsEditedFiles : uint
{
    Keep = 0,
    Overwrite = 1,
}

internal enum FactsPublishStatus : uint
{
    Unchanged = 0,
    Added = 1,
    Replaced = 2,
    Overwritten = 3,
    Deleted = 4,
    Edited = 5,
    NameCollision = 6,
    Failed = 7,
}

[Flags]
internal enum FactsFreshness : uint
{
    None = 0,
    JobMayRun = 1,
    OutdatedManualEntry = 2,
}

internal enum FactsFileProblem : uint
{
    Missing = 1,
    Changed = 2,
    CannotRead = 3,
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
    Lookup = 2,
    LookupSet = 3,
}

internal enum FactsComparison : uint
{
    Equal = 1,
    NotEqual = 2,
}

internal enum FactsPickOrder : uint
{
    Min = 1,
    Max = 2,
}

internal enum FactsBlockedIf : uint
{
    Missing = 1,
    Empty = 2,
}

[Flags]
internal enum FactsBlockingJobs : uint
{
    None = 0,
    OfCurrentFacts = 1,
    CanAddFacts = 2,
    Failed = 4,
    MissingFact = 8,
}

internal enum FactsFailedJobs : uint
{
    ExcludeFailedInRun = 0,
    ExcludeAllFailed = 1,
    Include = 2,
}

internal enum FactsDirection : uint
{
    Downstream = 1,
    Upstream = 2,
}

internal enum FactsMatchBlocks : uint
{
    Never = 0,
    IfUnmatched = 1,
    IfNullOrUnmatched = 2,
}

[StructLayout(LayoutKind.Sequential)]
internal readonly record struct NativeKindId(uint Number);

[StructLayout(LayoutKind.Sequential)]
internal readonly record struct NativePropertyId(uint Number);

[StructLayout(LayoutKind.Sequential)]
internal readonly record struct NativeOutputFolderId(uint Number);

[StructLayout(LayoutKind.Sequential)]
internal readonly record struct NativeRuleId(uint Number);

[StructLayout(LayoutKind.Sequential)]
internal readonly record struct NativeImplementationVersion(uint Number);

[StructLayout(LayoutKind.Sequential)]
internal readonly record struct NativeInputId(NativeRuleId Rule, uint Number);

/// <param name="Input">The input that searches.</param>
/// <param name="Property">A property of the fact to find.</param>
/// <param name="Comparison">How the property is compared.</param>
[StructLayout(LayoutKind.Sequential)]
internal readonly record struct NativeCondition(
    NativeInputId Input,
    NativePropertyId Property,
    FactsComparison Comparison);

[StructLayout(LayoutKind.Sequential)]
internal readonly record struct NativeMatchCondition(
    NativePropertyId Property,
    FactsComparison Comparison,
    NativePropertyId SetProperty);

[StructLayout(LayoutKind.Sequential)]
internal readonly record struct NativeMatchNullCheck(NativePropertyId SetProperty, FactsComparison Comparison);

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeMatch
{
    internal NativeInputId Set;
    internal NativeMatchCondition* Conditions;
    internal nuint ConditionCount;
    internal NativeMatchNullCheck* NullChecks;
    internal nuint NullCheckCount;
    internal FactsMatchBlocks Blocks;
}

[StructLayout(LayoutKind.Sequential)]
internal readonly record struct NativeRow(uint RowSet, uint Row);

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeTexts
{
    internal NativeText* Items;
    internal uint Count;
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativePropertyIds
{
    internal NativePropertyId* Items;
    internal uint Count;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativePropertyDeclaration
{
    internal NativeText Name;
    internal FactsType Type;
    internal FactsKeep Keep;
    internal FactsPropertyFlags Flags;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeRuleDeclaration
{
    internal NativeText Name;
    internal NativeImplementationVersion ImplementationVersion;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeInputDeclaration
{
    internal NativeText Name;
    internal NativeKindId Kind;
    internal FactsInputRole Role;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeOpenOptions
{
    internal NativeText Path;
    internal NativeText Password;
    internal NativeText Vfs;
    internal NativeText FilesFolder;
    internal FactsOpenMode Mode;
    internal uint BusyTimeoutMs;
    internal ulong ShuffleSeed;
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

    /// <summary>Returns null for 0, where the engine uses that for no time.</summary>
    internal DateTimeOffset? ToOptional() => Ticks == 0 ? null : PropertyCodec.FromUnixTicks(Ticks);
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
    internal FactsFileSource Source;
    internal long WrittenBy;
    internal uint Index;
    internal FactsFileFlags Flags;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeFileValue
{
    internal NativeText Folder;
    internal NativeText Path;
    internal NativeText FullPath;
    internal NativeFile File;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeInputFileOptions
{
    internal FactsFileHashing Hashing;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeChangedFilesOptions
{
    internal FactsFileHashing Hashing;
    internal NativeBool CountFiles;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeFileCheckProgress
{
    internal uint CheckedCount;
    internal uint TotalCount;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeDeletedFileCounts
{
    internal ulong DeletedBytes;
    internal uint DeletedCount;
    internal uint NotDeletedCount;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeNotDeletedFile
{
    internal NativeText FullPath;
    internal NativeText Message;
    internal OptionalOsErrorCode OsErrorCode;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativePublishOptions
{
    internal FactsEditedFiles EditedFiles;
    internal FactsFileHashing Hashing;
    internal NativeBool DryRun;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativePublishError
{
    /// <summary>Empty if there is no error.</summary>
    internal NativeText Message;
    internal OptionalOsErrorCode OsErrorCode;

    internal readonly OptionalPublishError ToOptional()
    {
        if (Message.Length == 0)
        {
            return OptionalPublishError.Null;
        }
        return new PublishError(Message.ToString(), OsErrorCode);
    }
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativePublishedFile
{
    internal NativeText Path;
    internal FactsPublishStatus Status;
    internal FactsFreshness Freshness;
    internal uint FactCount;
    internal NativePublishError Error;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeChangedFile
{
    internal NativeFileValue File;
    internal FactsFileProblem Problem;
    internal NativeBool HasJob;
    internal NativeJobReference Job;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeChanges
{
    internal uint Added;
    internal uint Changed;
    internal uint Retracted;
    internal uint Unchanged;
    internal uint ManualEntries;
    internal uint WithdrawnEntries;
    internal uint RerunRequests;
}

/// <summary>A <c>bool</c> of C in a struct.</summary>
[StructLayout(LayoutKind.Sequential)]
internal readonly struct NativeBool(bool value)
{
    private readonly byte _value = value ? (byte) 1 : (byte) 0;

    public static implicit operator bool(NativeBool value) => value._value != 0;
}

/// <summary>Names a job.</summary>
[StructLayout(LayoutKind.Sequential)]
internal struct NativeJobReference
{
    internal NativeRuleId Rule;
    internal NativeBool HasKey;
    internal NativeRow Key;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeManualEntry
{
    internal NativeRow Fact;
    internal NativeBool IsRetraction;
    internal NativeText Note;
    internal NativeTimestamp EnteredAt;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeOutdatedManualEntry
{
    internal NativeManualEntry Entry;
    internal NativeBool HasThen;
    internal NativeRow Then;
    internal NativeBool HasNow;
    internal NativeRow Now;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeCollision
{
    internal NativeRow Key;
    internal uint CandidateCount;
    internal NativeBool Differs;
    internal NativeBool HasManualEntry;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeCandidate
{
    internal NativeJobReference Job;
    internal NativeRow Fact;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeClosure
{
    internal nint StartKeys;
    internal FactsDirection Direction;
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeFrontierOptions
{
    internal NativeClosure* Closure;
    internal FactsBlockingJobs BlockedBy;
    internal FactsFailedJobs FailedJobs;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeJobCounts
{
    internal uint ToRun;
    internal uint Unchanged;
    internal uint Blocked;
    internal uint SeveralFound;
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

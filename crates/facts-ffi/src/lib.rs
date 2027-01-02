//! The C functions of the engine.
//!
//! The pointers of the C functions are references here, so that the compiler checks their use:
//! `Option<&mut MaybeUninit<T>>` is a pointer that may be NULL, to a `T` that may not be set yet.
//! `FactsError` in the C comments is set only if the call fails.

#![expect(
    clippy::doc_markdown,
    reason = "Doxygen does not recognize names in backticks after its tags"
)]

mod batch;
mod changes;
mod claimed_jobs;
mod cleanup;
mod compared;
mod conditions;
mod data;
mod engine;
mod error;
mod files;
mod guard;
mod handles;
mod history;
mod job_queries;
mod lineage;
mod pages;
mod publishing;
mod query;
mod reports;
mod rules;
mod runs;
mod schema;
mod sqlite;
mod types;
#[cfg(windows)]
mod windows;
mod written_files;

#[cfg(test)]
mod tests;

pub use batch::{
    FactsBatch, facts_batch_add, facts_batch_clear, facts_batch_create, facts_batch_free,
    facts_batch_set_file, facts_batch_set_fingerprint, facts_batch_set_hash,
    facts_batch_set_integer, facts_batch_set_text, facts_batch_set_timestamp,
};
pub use changes::{
    FactsChangeSet, facts_change_set_add_manual_entries, facts_change_set_create,
    facts_change_set_free, facts_change_set_prepare_files, facts_change_set_record,
    facts_change_set_request_rerun, facts_change_set_rescan, facts_change_set_retract,
    facts_change_set_save, facts_change_set_withdraw_manual_entries,
};
pub use claimed_jobs::{
    FactsClaimedJobs, facts_claimed_jobs_count, facts_claimed_jobs_facts, facts_claimed_jobs_free,
    facts_input_count, facts_input_row, facts_job_attempt,
};
pub use cleanup::{
    FactsDeletedFileCounts, FactsDeletedFiles, FactsNotDeletedFile, facts_delete_unused_files,
    facts_deleted_file_counts, facts_deleted_files_free, facts_get_not_deleted_file,
};
pub use conditions::{
    FactsComparison, FactsCondition, FactsMatch, FactsMatchBlocks, FactsMatchCondition,
    FactsMatchNullCheck, facts_input_match, facts_input_where_earlier_missing,
    facts_input_where_fingerprint, facts_input_where_hash, facts_input_where_input,
    facts_input_where_integer, facts_input_where_missing, facts_input_where_text,
    facts_input_where_timestamp,
};
pub use data::{
    FactsData, FactsRow, facts_data_free, facts_get_file, facts_get_fingerprint, facts_get_hash,
    facts_get_integer, facts_get_text, facts_get_timestamp, facts_row_count, facts_row_set_count,
    facts_row_set_kind,
};
pub use engine::{
    FactsNeed, FactsOpenOptions, facts_cancel, facts_cancel_close, facts_cancel_create,
    facts_close, facts_create_files_folder, facts_get_need, facts_kind_id, facts_migrate,
    facts_open, facts_partition_close, facts_partition_open, facts_property_id,
    facts_use_files_folder,
};
pub use error::{
    FACTS_DETAIL_SIZE, FactsDatabaseError, FactsError, FactsErrorCode, FactsErrorData,
    FactsFileError, FactsJobNotFound, FactsRunAlreadyOpen, FactsSqliteTooOld, FactsText,
    FactsTexts,
};
pub use files::{
    FactsInputFileOptions, facts_hash, facts_hasher_close, facts_hasher_create,
    facts_hasher_finish, facts_hasher_update, facts_input_file,
};
pub use handles::{
    FactsCancel, FactsChunk, FactsEngine, FactsFrontier, FactsHasher, FactsPartition, FactsQuery,
    FactsRun,
};
pub use history::{
    FactsAttemptEnding, FactsAttemptPage, FactsAttemptRecord, FactsRunEnding, FactsRunPage,
    FactsRunRecord, facts_attempt_page_count, facts_attempt_page_facts, facts_attempt_page_free,
    facts_get_attempt, facts_get_attempt_change, facts_get_run, facts_query_attempt_details,
    facts_query_attempts, facts_query_next_attempts, facts_query_next_runs,
    facts_query_run_attempt_details, facts_query_run_attempts, facts_query_runs,
    facts_run_page_count, facts_run_page_free,
};
pub use job_queries::{
    FactsInputChange, FactsJob, FactsJobPage, FactsJobReference, FactsJobStates, FactsMissingInput,
    FactsStaleReasons, facts_get_fact_without_match, facts_get_job, facts_get_job_above,
    facts_get_job_change, facts_get_missing_input, facts_job_page_count, facts_job_page_facts,
    facts_job_page_free, facts_query_job_details, facts_query_jobs, facts_query_next_jobs,
};
pub use lineage::{
    FactsLineage, FactsLineageFact, FactsLineageJob, FactsLineageRead, facts_get_lineage_fact,
    facts_get_lineage_job, facts_get_lineage_read, facts_get_lineage_read_fact,
    facts_lineage_fact_count, facts_lineage_facts, facts_lineage_free, facts_lineage_job_count,
    facts_query_lineage,
};
pub use publishing::{
    FactsEditedFiles, FactsFreshness, FactsPublishError, FactsPublishOptions, FactsPublishResult,
    FactsPublishStatus, FactsPublishedFile, facts_get_published_fact, facts_get_published_file,
    facts_publish, facts_publish_result_facts, facts_publish_result_free,
    facts_published_file_count,
};
pub use query::{
    FactsChangedFilesOptions, FactsFilter, facts_filter_and, facts_filter_create,
    facts_filter_fingerprint, facts_filter_free, facts_filter_hash, facts_filter_integer,
    facts_filter_missing, facts_filter_not, facts_filter_or, facts_filter_text,
    facts_filter_timestamp, facts_query_changed_files, facts_query_close, facts_query_collisions,
    facts_query_current, facts_query_facts_by_file, facts_query_manual_entries, facts_query_next,
    facts_query_outdated_manual_entries,
};
pub use reports::{
    FactsCandidate, FactsChangedFile, FactsChangedFilePage, FactsCollision, FactsCollisionPage,
    FactsFileCheckProgress, FactsFileProblem, FactsManualEntry, FactsManualEntryPage,
    FactsOutdatedManualEntry, FactsOutdatedManualEntryPage, facts_changed_file_page_count,
    facts_changed_file_page_facts, facts_changed_file_page_free, facts_changed_file_page_progress,
    facts_collision_page_count, facts_collision_page_facts, facts_collision_page_free,
    facts_get_candidate, facts_get_changed_file, facts_get_collision, facts_get_manual_entry,
    facts_get_outdated_manual_entry, facts_manual_entry_page_count, facts_manual_entry_page_facts,
    facts_manual_entry_page_free, facts_outdated_manual_entry_page_count,
    facts_outdated_manual_entry_page_facts, facts_outdated_manual_entry_page_free,
    facts_query_next_changed_files, facts_query_next_collisions, facts_query_next_manual_entries,
    facts_query_next_outdated_manual_entries,
};
pub use rules::{
    FactsBlockedIf, FactsBlockingJobs, FactsCardinality, FactsInputDeclaration, FactsInputRole,
    FactsPickOrder, FactsRuleDeclaration, facts_input_blocked_by, facts_input_blocked_if,
    facts_input_invalidated_only_by_existence, facts_input_invalidated_when_any_of_these_change,
    facts_input_pick, facts_rule_add_input, facts_rule_add_output, facts_rule_at, facts_rule_count,
    facts_rule_id, facts_schema_add_rule,
};
pub use runs::{
    FactsChunkCounts, FactsClosure, FactsDirection, FactsFailedJobs, FactsFrontierOptions,
    FactsJobCounts, facts_chunk_finish, facts_complete, facts_fail, facts_frontier_claim,
    facts_frontier_close, facts_frontier_open, facts_run_close, facts_run_finish, facts_run_start,
};
pub use schema::{
    FactsPropertyDeclaration, FactsSchema, facts_schema_add_input_folder, facts_schema_add_kind,
    facts_schema_add_output_folder, facts_schema_add_property, facts_schema_add_published_file,
    facts_schema_create, facts_schema_free,
};
pub use sqlite::{
    FACTS_SQLITE_VERSION_MAJOR_SHIFT, FACTS_SQLITE_VERSION_MINOR_SHIFT,
    FACTS_SQLITE_VERSION_PART_MASK, FactsSqliteSource, FactsSqliteVersion, facts_sqlite_info,
    facts_use_bundled_sqlite, sqlite3_facts_init,
};
pub use types::{
    FACTS_ALL_RULES, FACTS_ALL_RULES_NUMBER, FACTS_PARTITION_KEY, FACTS_PARTITION_KEY_NUMBER,
    FactsAttemptId, FactsChanges, FactsFile, FactsFileFlags, FactsFileSource, FactsFileValue,
    FactsHash, FactsImplementationVersion, FactsInputId, FactsKeep, FactsKindId, FactsOpenMode,
    FactsOutputFolderId, FactsPartitionMode, FactsPropertyFlags, FactsPropertyId, FactsPropertyIds,
    FactsRuleId, FactsRunId, FactsTimestamp, FactsType,
};
pub use written_files::{
    FactsFileWriter, facts_change_set_copy_file, facts_change_set_create_file,
    facts_file_writer_complete, facts_file_writer_free, facts_file_writer_write,
    facts_job_copy_file, facts_job_create_file,
};

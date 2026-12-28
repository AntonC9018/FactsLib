//! Change set building and transactional save functions.

use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use facts_core::{ChangeSet, FactBatch, ValueError, WrittenFiles};

use crate::batch::FactsBatch;
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{
    CLOSED_PARTITION, FactsCancel, FactsPartition, NO_CANCEL, PartitionHandle, get_partition,
};
use crate::types::{FactsChanges, FactsKindId, FactsRuleId, now, text_as_str};

/// Pending changes owned by the caller and freed with `facts_change_set_free`.
pub struct FactsChangeSet {
    partition: Arc<PartitionHandle>,
    inner: ChangeSet,
    /// The files of `inner`, once they were prepared. Writing them needs no engine.
    files: Option<Arc<WrittenFiles>>,
    saved: bool,
}

impl std::fmt::Debug for FactsChangeSet {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FactsChangeSet")
            .field("saved", &self.saved)
            .finish_non_exhaustive()
    }
}

/// @brief Creates an empty change set for `partition`.
/// @param partition Open partition handle.
/// @param[out] changes Receives the new change set pointer. Caller frees it with `facts_change_set_free`.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_change_set_create(
    partition: FactsPartition,
    changes: Option<&mut MaybeUninit<*mut FactsChangeSet>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let changes_out = changes.ok_or_else(|| Failure::invalid_argument("`changes` is NULL"))?;
        let partition = get_partition(partition)?;
        partition.run("facts_change_set_create", NO_CANCEL, |_stopped| {
            let created = Box::new(FactsChangeSet {
                partition: Arc::clone(&partition),
                inner: ChangeSet::new(&partition.engine.schema),
                files: None,
                saved: false,
            });
            changes_out.write(Box::into_raw(created));
            Ok(())
        })
    })
}

/// @brief Prepares `changes` for files: gives them a folder of their own, and locks it. Call this before
/// `facts_change_set_create_file` and `facts_change_set_copy_file`, which do not use the database. Does
/// nothing if that was done already.
/// @param changes Change set to update.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `cancel` is invalid, or the partition or engine of `changes` was
/// closed.
/// @retval FACTS_ERROR_ALREADY_SAVED `changes` was already saved.
/// @retval FACTS_ERROR_NEEDS_FILES_FOLDER The files folder has disappeared. `detail` holds its path.
/// @retval FACTS_ERROR_ENGINE_FILE A folder or lock could not be created. `detail` holds the path.
/// @retval FACTS_ERROR_CANCELLED The call was cancelled.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_change_set_prepare_files(
    changes: Option<&mut FactsChangeSet>,
    cancel: FactsCancel,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let changes = changes.ok_or_else(|| Failure::invalid_argument("`changes` is NULL"))?;
        changes.prepare_files(cancel)
    })
}

impl FactsChangeSet {
    fn prepare_files(&mut self, cancel: FactsCancel) -> Result<(), Failure> {
        let partition = Arc::clone(&self.partition);
        partition.run("facts_change_set_prepare_files", cancel, |stopped| {
            if self.saved {
                return Err(Failure::already_saved());
            }
            if self.files.is_none() {
                let mut state = partition.engine.lock_state(stopped)?;
                let files = state.engine_mut()?.change_set_files(&mut self.inner)?;
                self.files = Some(files);
            }
            Ok(())
        })
    }

    /// Adds a file for the C function `name`.
    pub(crate) fn add_file(
        &mut self,
        name: &'static str,
        cancel: FactsCancel,
        add: impl FnOnce(&Arc<WrittenFiles>, &AtomicBool) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        let partition = Arc::clone(&self.partition);
        partition.run(name, cancel, |stopped| {
            if self.saved {
                return Err(Failure::already_saved());
            }
            let files = self.files.as_ref().ok_or_else(|| {
                Failure::out_of_order("the files of the change set were not prepared".to_owned())
            })?;
            // Others can use the engine meanwhile.
            add(files, stopped)
        })
    }
}

/// Does the work of a function that adds to a change set.
fn edit(
    changes: Option<&mut FactsChangeSet>,
    error: Option<&mut MaybeUninit<FactsError>>,
    add: impl FnOnce(&mut ChangeSet) -> Result<(), Failure>,
) -> FactsErrorCode {
    guard::call(error, || {
        let changes = changes.ok_or_else(|| Failure::invalid_argument("`changes` is NULL"))?;
        let engine = Arc::clone(&changes.partition.engine);
        // Not a call on the engine: closing it does not wait for this. Check before `call_engine`
        // so a poisoned-then-closed engine reports `INVALID_HANDLE`.
        if changes.partition.is_closed() {
            return Err(Failure::invalid_handle(CLOSED_PARTITION));
        }
        guard::call_engine(&engine, || {
            if changes.saved {
                return Err(Failure::already_saved());
            }
            add(&mut changes.inner)
        })
    })
}

fn read_note(note: &FactsText) -> Result<&str, Failure> {
    // SAFETY: C callers pass a readable `FactsText` valid for the call.
    unsafe { text_as_str(*note, "`note.data` is NULL", "`note` is not valid UTF-8") }
}

fn add_change(
    changes: Option<&mut FactsChangeSet>,
    (batch_is_null, batch): (&'static str, Option<&FactsBatch>),
    note: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
    add: impl FnOnce(&mut ChangeSet, &FactBatch, &str) -> Result<(), ValueError>,
) -> FactsErrorCode {
    edit(changes, error, |changes| {
        let batch = batch.ok_or_else(|| Failure::invalid_argument(batch_is_null))?;
        add(changes, &batch.inner, read_note(&note)?)?;
        Ok(())
    })
}

/// @brief Copies facts to record into `changes`.
/// @param changes Change set to update.
/// @param facts Batch of facts to record.
/// @param note Optional note as UTF-8, or empty.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or UTF-8.
/// @retval FACTS_ERROR_INVALID_VALUE `facts` is invalid for the schema.
/// @retval FACTS_ERROR_INVALID_HANDLE The partition or engine of `changes` was closed.
/// @retval FACTS_ERROR_ALREADY_SAVED `changes` was already saved.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_change_set_record(
    changes: Option<&mut FactsChangeSet>,
    facts: Option<&FactsBatch>,
    note: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    add_change(
        changes,
        ("`facts` is NULL", facts),
        note,
        error,
        ChangeSet::record,
    )
}

/// @brief Copies keys to retract into `changes`.
///
/// If a rule outputs the facts, this adds manual entries that say that there are no such facts.
/// @param changes Change set to update.
/// @param keys Batch containing only key properties of the rows to retract.
/// @param note Optional note as UTF-8, or empty.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or UTF-8.
/// @retval FACTS_ERROR_INVALID_VALUE `keys` is invalid for the schema.
/// @retval FACTS_ERROR_INVALID_HANDLE The partition or engine of `changes` was closed.
/// @retval FACTS_ERROR_ALREADY_SAVED `changes` was already saved.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_change_set_retract(
    changes: Option<&mut FactsChangeSet>,
    keys: Option<&FactsBatch>,
    note: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    add_change(
        changes,
        ("`keys` is NULL", keys),
        note,
        error,
        ChangeSet::retract,
    )
}

/// @brief Replaces the full set of input facts of `kind`, retracting any omitted keys.
/// @param changes Change set to update.
/// @param kind Fact kind id being rescanned.
/// @param facts Batch holding every present input fact of `kind`.
/// @param note Optional note as UTF-8, or empty.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or UTF-8.
/// @retval FACTS_ERROR_INVALID_VALUE `kind` or `facts` is invalid for the schema.
/// @retval FACTS_ERROR_INVALID_HANDLE The partition or engine of `changes` was closed.
/// @retval FACTS_ERROR_ALREADY_SAVED `changes` was already saved.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_change_set_rescan(
    changes: Option<&mut FactsChangeSet>,
    kind: FactsKindId,
    facts: Option<&FactsBatch>,
    note: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    add_change(
        changes,
        ("`facts` is NULL", facts),
        note,
        error,
        |changes, facts, note| changes.rescan(kind.into(), facts, note),
    )
}

/// @brief Copies derived facts that the user entered into `changes`. Each counts instead of what jobs
/// output for that fact, until it is withdrawn. Entering a fact again replaces the entry.
/// @param changes Change set to update.
/// @param facts Batch of facts of kinds that rules output. Their files must be created with
/// `facts_change_set_create_file` or `facts_change_set_copy_file` for `changes`.
/// @param note Optional note as UTF-8, or empty.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or UTF-8.
/// @retval FACTS_ERROR_INVALID_VALUE `facts` is invalid for the schema, has a fact of a kind that no
/// rule outputs, or has a file that was not created for `changes`.
/// @retval FACTS_ERROR_INVALID_HANDLE The partition or engine of `changes` was closed.
/// @retval FACTS_ERROR_ALREADY_SAVED `changes` was already saved.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_change_set_add_manual_entries(
    changes: Option<&mut FactsChangeSet>,
    facts: Option<&FactsBatch>,
    note: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    add_change(
        changes,
        ("`facts` is NULL", facts),
        note,
        error,
        ChangeSet::add_manual_entries,
    )
}

/// @brief Copies the keys of manual entries to withdraw into `changes`. The facts are then what jobs
/// output again. If a fact has no manual entry, nothing happens.
/// @param changes Change set to update.
/// @param keys Batch containing only key properties of facts of kinds that rules output.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer.
/// @retval FACTS_ERROR_INVALID_VALUE `keys` is invalid for the schema, or has a key of a kind that no
/// rule outputs.
/// @retval FACTS_ERROR_INVALID_HANDLE The partition or engine of `changes` was closed.
/// @retval FACTS_ERROR_ALREADY_SAVED `changes` was already saved.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_change_set_withdraw_manual_entries(
    changes: Option<&mut FactsChangeSet>,
    keys: Option<&FactsBatch>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    edit(changes, error, |changes| {
        let keys = keys.ok_or_else(|| Failure::invalid_argument("`keys` is NULL"))?;
        changes.withdraw_manual_entries(&keys.inner)?;
        Ok(())
    })
}

/// @brief Adds a request to run jobs again to `changes`. The jobs are stale until an attempt that was
/// claimed after the save is accepted.
///
/// The jobs must exist once the other changes are saved. Otherwise `facts_change_set_save` returns
/// `FACTS_ERROR_JOB_NOT_FOUND` and saves nothing.
/// @param changes Change set to update.
/// @param rule Rule id.
/// @param keys Batch containing only the keys of the anchor facts of the jobs, or NULL for a rule
/// without an anchor.
/// @param note Optional note as UTF-8, or empty.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or UTF-8.
/// @retval FACTS_ERROR_INVALID_VALUE `rule` or `keys` is invalid for the schema, or `keys` does not fit
/// the anchor of the rule.
/// @retval FACTS_ERROR_INVALID_HANDLE The partition or engine of `changes` was closed.
/// @retval FACTS_ERROR_ALREADY_SAVED `changes` was already saved.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_change_set_request_rerun(
    changes: Option<&mut FactsChangeSet>,
    rule: FactsRuleId,
    keys: Option<&FactsBatch>,
    note: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    edit(changes, error, |changes| {
        let keys = keys.map(|keys| &keys.inner);
        changes.request_rerun(rule.into(), keys, read_note(&note)?)?;
        Ok(())
    })
}

/// @brief Saves `changes` in one transaction. Can be retried after failure; not after success.
/// @param changes Change set to save.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] counts Receives how many facts, manual entries and rerun requests were changed.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `cancel` is invalid, or the partition/engine was closed.
/// @retval FACTS_ERROR_ALREADY_SAVED `changes` was already saved.
/// @retval FACTS_ERROR_NEEDS_MIGRATION `facts_migrate` has not been called yet.
/// @retval FACTS_ERROR_NEEDS_FILES_FOLDER The files folder is missing. `detail` holds its path.
/// @retval FACTS_ERROR_JOB_NOT_FOUND A job to run again does not exist. Sets `data.job_not_found`.
/// @retval FACTS_ERROR_CANCELLED The save was cancelled.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_change_set_save(
    changes: Option<&mut FactsChangeSet>,
    cancel: FactsCancel,
    counts: Option<&mut MaybeUninit<FactsChanges>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let changes = changes.ok_or_else(|| Failure::invalid_argument("`changes` is NULL"))?;
        let counts_out = counts.ok_or_else(|| Failure::invalid_argument("`counts` is NULL"))?;
        let partition = Arc::clone(&changes.partition);
        partition.run("facts_change_set_save", cancel, |stopped| {
            if changes.saved {
                return Err(Failure::already_saved());
            }
            let recorded_at = now()?;
            let saved_counts = partition.engine.lock_state(stopped)?.engine_mut()?.save(
                partition.partition_id,
                &changes.inner,
                recorded_at,
                stopped,
            )?;
            changes.saved = true;
            counts_out.write(FactsChanges {
                added: saved_counts.added,
                changed: saved_counts.changed,
                retracted: saved_counts.retracted,
                unchanged: saved_counts.unchanged,
                manual_entries: saved_counts.manual_entries,
                withdrawn_entries: saved_counts.withdrawn_entries,
                rerun_requests: saved_counts.rerun_requests,
            });
            Ok(())
        })
    })
}

/// @brief Frees a change set created by `facts_change_set_create`, and deletes the files that were
/// created for it but that no saved entry has. Passing NULL does nothing.
/// @param changes Change set to free, or NULL.
///
/// # Safety
/// `changes` must be NULL or a live pointer returned by `facts_change_set_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_change_set_free(changes: *mut FactsChangeSet) {
    if !changes.is_null() {
        // SAFETY: caller guarantees `changes` was allocated by `facts_change_set_create` and is not freed twice.
        let _ = unsafe { Box::from_raw(changes) };
    }
}

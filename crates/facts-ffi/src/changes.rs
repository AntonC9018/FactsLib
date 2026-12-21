//! Change set building and transactional save functions.

use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

use facts_core::{ChangeSet, KindId};

use crate::batch::FactsBatch;
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{
    FactsCancel, FactsPartition, PartitionHandle, get_cancel_flag, get_partition, lock,
};
use crate::types::{FactsChanges, system_time_to_ticks, text_as_str};

/// Pending input fact changes owned by the caller and freed with `facts_change_set_free`.
pub struct FactsChangeSet {
    partition: Arc<PartitionHandle>,
    inner: ChangeSet,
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
        guard::call_engine(&partition.engine, || {
            let _partition_guard = partition.gate.enter("Invalid or closed partition handle")?;
            let _engine_guard = partition
                .engine
                .gate
                .enter("Invalid or closed partition handle")?;
            let schema = {
                let state = lock(&partition.engine.state)?;
                Arc::clone(state.engine()?.schema())
            };
            let created = Box::new(FactsChangeSet {
                partition: Arc::clone(&partition),
                inner: ChangeSet::new(&schema),
                saved: false,
            });
            changes_out.write(Box::into_raw(created));
            Ok(())
        })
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
    guard::call(error, || {
        let changes = changes.ok_or_else(|| Failure::invalid_argument("`changes` is NULL"))?;
        let facts = facts.ok_or_else(|| Failure::invalid_argument("`facts` is NULL"))?;
        if changes.saved {
            return Err(Failure::already_saved());
        }
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let note =
            unsafe { text_as_str(note, "`note.data` is NULL", "`note` is not valid UTF-8") }?;
        changes.inner.record(&facts.inner, note)?;
        Ok(())
    })
}

/// @brief Copies keys to retract into `changes`.
/// @param changes Change set to update.
/// @param keys Batch containing only key properties of the rows to retract.
/// @param note Optional note as UTF-8, or empty.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or UTF-8.
/// @retval FACTS_ERROR_INVALID_VALUE `keys` is invalid for the schema.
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
    guard::call(error, || {
        let changes = changes.ok_or_else(|| Failure::invalid_argument("`changes` is NULL"))?;
        let keys = keys.ok_or_else(|| Failure::invalid_argument("`keys` is NULL"))?;
        if changes.saved {
            return Err(Failure::already_saved());
        }
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let note =
            unsafe { text_as_str(note, "`note.data` is NULL", "`note` is not valid UTF-8") }?;
        changes.inner.retract(&keys.inner, note)?;
        Ok(())
    })
}

/// @brief Replaces the full set of input facts of `kind`, retracting any omitted keys.
/// @param changes Change set to update.
/// @param kind Fact kind number being rescanned.
/// @param facts Batch holding every present input fact of `kind`.
/// @param note Optional note as UTF-8, or empty.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or UTF-8.
/// @retval FACTS_ERROR_INVALID_VALUE `kind` or `facts` is invalid for the schema.
/// @retval FACTS_ERROR_ALREADY_SAVED `changes` was already saved.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_change_set_rescan(
    changes: Option<&mut FactsChangeSet>,
    kind: u32,
    facts: Option<&FactsBatch>,
    note: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let changes = changes.ok_or_else(|| Failure::invalid_argument("`changes` is NULL"))?;
        let facts = facts.ok_or_else(|| Failure::invalid_argument("`facts` is NULL"))?;
        if changes.saved {
            return Err(Failure::already_saved());
        }
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let note =
            unsafe { text_as_str(note, "`note.data` is NULL", "`note` is not valid UTF-8") }?;
        changes.inner.rescan(KindId(kind), &facts.inner, note)?;
        Ok(())
    })
}

/// @brief Saves `changes` in one transaction. Can be retried after failure; not after success.
/// @param changes Change set to save.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] counts Receives the counts of added, changed, retracted, and unchanged facts.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `cancel` is invalid, or the partition/engine was closed.
/// @retval FACTS_ERROR_ALREADY_SAVED `changes` was already saved.
/// @retval FACTS_ERROR_NEEDS_MIGRATION `facts_migrate` has not been called yet.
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
        if changes.saved {
            return Err(Failure::already_saved());
        }
        let engine_handle = Arc::clone(&changes.partition.engine);
        guard::call_engine(&engine_handle, || {
            let _partition_guard = changes
                .partition
                .gate
                .enter("Invalid or closed partition handle")?;
            let _engine_guard = engine_handle
                .gate
                .enter("Invalid or closed engine handle")?;
            let cancel_flag = get_cancel_flag(cancel)?;
            let default_cancel = AtomicBool::new(false);
            let flag = cancel_flag.as_deref().unwrap_or(&default_cancel);
            let recorded_at = system_time_to_ticks(SystemTime::now())?;

            let saved_counts = {
                let mut state = lock(&engine_handle.state)?;
                state.engine_mut()?.save(
                    changes.partition.partition_id,
                    &changes.inner,
                    recorded_at,
                    flag,
                )?
            };
            changes.saved = true;
            counts_out.write(FactsChanges {
                added: saved_counts.added,
                changed: saved_counts.changed,
                retracted: saved_counts.retracted,
                unchanged: saved_counts.unchanged,
            });
            Ok(())
        })
    })
}

/// @brief Frees a change set created by `facts_change_set_create`. Passing NULL does nothing.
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

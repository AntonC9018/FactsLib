//! Deleting the files that no fact has.

use std::mem::MaybeUninit;

use facts_core::{DeletedFiles, NotDeletedFile};

use crate::data::count_of;
use crate::error::{FactsError, FactsErrorCode, FactsOsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{FactsCancel, FactsEngine, get_engine};
use crate::pages::{free, item_at};
use crate::types::bytes_to_facts_text;

/// What `facts_delete_unused_files` did, owned by the caller and freed with `facts_deleted_files_free`.
#[derive(Debug)]
pub struct FactsDeletedFiles {
    counts: FactsDeletedFileCounts,
    not_deleted: Vec<NotDeleted>,
}

#[derive(Debug)]
struct NotDeleted {
    full_path: String,
    message: String,
    os_error_code: FactsOsErrorCode,
}

/// How many files were deleted. Their folders do not count.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsDeletedFileCounts {
    pub deleted_bytes: u64,
    pub deleted_count: u32,
    /// How many files and folders `facts_get_not_deleted_file` has.
    pub not_deleted_count: u32,
}

/// An unused file that is still there, or a folder that could not be read and may have some. The next
/// cleanup tries it again.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsNotDeletedFile {
    pub full_path: FactsText,
    pub message: FactsText,
    pub os_error_code: FactsOsErrorCode,
}

impl FactsDeletedFiles {
    fn new(deleted: DeletedFiles) -> Result<Self, Failure> {
        Ok(Self {
            counts: FactsDeletedFileCounts {
                deleted_bytes: deleted.deleted_bytes,
                deleted_count: deleted.deleted_count,
                not_deleted_count: count_of(&deleted.not_deleted)?,
            },
            not_deleted: deleted
                .not_deleted
                .into_iter()
                .map(NotDeleted::from)
                .collect(),
        })
    }
}

impl From<NotDeletedFile> for NotDeleted {
    fn from(file: NotDeletedFile) -> Self {
        Self {
            full_path: file.path.to_string_lossy().into_owned(),
            message: file.cause.to_string(),
            os_error_code: FactsOsErrorCode::from(&file.cause),
        }
    }
}

/// Does the work of a getter of a result.
fn get<T>(
    result: Option<&FactsDeletedFiles>,
    value: Option<&mut MaybeUninit<T>>,
    null_message: &'static str,
    read: impl FnOnce(&FactsDeletedFiles) -> Result<T, Failure>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let result = result.ok_or_else(|| Failure::invalid_argument("`result` is NULL"))?;
        let value = value.ok_or_else(|| Failure::invalid_argument(null_message))?;
        value.write(read(result)?);
        Ok(())
    })
}

/// @brief Deletes the files of jobs and change sets that no current fact has, in all partitions. Leaves
/// out those of change sets that are not freed yet. A file that cannot be deleted does not stop the
/// others: see `facts_get_not_deleted_file`.
/// @param engine Open engine handle.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] result Receives what was deleted (caller frees with `facts_deleted_files_free`).
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success, also if some files could not be deleted.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` or `cancel` is invalid or closed.
/// @retval FACTS_ERROR_NEEDS_MIGRATION `facts_migrate` has not been called yet.
/// @retval FACTS_ERROR_NEEDS_FILES_FOLDER The files folder is missing. `detail` holds its path.
/// @retval FACTS_ERROR_RUN_ALREADY_OPEN A partition has an open run. Sets `data.run_already_open`.
/// @retval FACTS_ERROR_ENGINE_FILE The files folder or a lock could not be read. `detail` holds the
/// path.
/// @retval FACTS_ERROR_CANCELLED The call was cancelled. Some files may be deleted already.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata or rows are damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_delete_unused_files(
    engine: FactsEngine,
    cancel: FactsCancel,
    result: Option<&mut MaybeUninit<*mut FactsDeletedFiles>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let result_out = result.ok_or_else(|| Failure::invalid_argument("`result` is NULL"))?;
        let handle = get_engine(engine)?;
        handle.run_cancellable("facts_delete_unused_files", cancel, |stopped| {
            let unused = handle
                .lock_state(stopped)?
                .engine_mut()?
                .find_unused_files()?;
            // Others can use the engine meanwhile.
            let deleted = FactsDeletedFiles::new(unused.delete(stopped)?)?;
            result_out.write(Box::into_raw(Box::new(deleted)));
            Ok(())
        })
    })
}

/// @brief Counts the files that were deleted, and those that could not be.
/// @param result Result of `facts_delete_unused_files`.
/// @param[out] counts Receives the counts.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_deleted_file_counts(
    result: Option<&FactsDeletedFiles>,
    counts: Option<&mut MaybeUninit<FactsDeletedFileCounts>>,
) -> FactsErrorCode {
    get(result, counts, "`counts` is NULL", |result| {
        Ok(result.counts)
    })
}

/// @brief Reads a file that could not be deleted. Its texts stay valid until `result` is freed.
/// @param result Result of `facts_delete_unused_files`.
/// @param index Which one, less than `not_deleted_count` of `facts_deleted_file_counts`.
/// @param[out] file Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `index` is out of range.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_not_deleted_file(
    result: Option<&FactsDeletedFiles>,
    index: u32,
    file: Option<&mut MaybeUninit<FactsNotDeletedFile>>,
) -> FactsErrorCode {
    get(result, file, "`file` is NULL", |result| {
        let file = item_at(&result.not_deleted, index)?;
        Ok(FactsNotDeletedFile {
            full_path: bytes_to_facts_text(file.full_path.as_bytes()),
            message: bytes_to_facts_text(file.message.as_bytes()),
            os_error_code: file.os_error_code,
        })
    })
}

/// @brief Frees what a cleanup returned. Passing NULL does nothing.
/// @param result Result to free, or NULL.
///
/// # Safety
/// `result` must be NULL or a live pointer returned by `facts_delete_unused_files`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_deleted_files_free(result: *mut FactsDeletedFiles) {
    // SAFETY: forwarded from caller.
    unsafe { free(result) }
}

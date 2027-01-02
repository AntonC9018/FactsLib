//! Publishing files to an output folder.

use std::mem::MaybeUninit;
use std::sync::Arc;

use facts_core::{
    EditedFiles, Freshness, PublishError, PublishLock, PublishOptions, PublishResult,
    PublishStatus, PublishedFile, RowPosition,
};

use crate::data::{FactsData, FactsRow, count_of, read_data};
use crate::error::{FactsError, FactsErrorCode, FactsOsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{FactsCancel, FactsPartition, PartitionHandle, get_partition};
use crate::reports::{Next, Page, item_at, row_of};
use crate::types::{
    FactsFileHashing, FactsOutputFolderId, bytes_to_facts_text, combine_flags, read_flag,
    read_option,
};

/// What to do with files of the output folder that the user edited.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsEditedFiles {
    /// Leave them, and report them.
    FactsKeepEdited = 0,
    /// Replace those that a current fact has. The others stay.
    FactsOverwriteEdited = 1,
}

impl TryFrom<u32> for FactsEditedFiles {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::FactsKeepEdited),
            1 => Ok(Self::FactsOverwriteEdited),
            _ => Err("Unknown `edited_files` value"),
        }
    }
}

impl From<FactsEditedFiles> for EditedFiles {
    fn from(edited: FactsEditedFiles) -> Self {
        match edited {
            FactsEditedFiles::FactsKeepEdited => Self::Keep,
            FactsEditedFiles::FactsOverwriteEdited => Self::Overwrite,
        }
    }
}

/// How `facts_publish` works. All zero is the default.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsPublishOptions {
    pub edited_files: MaybeUninit<FactsEditedFiles>,
    /// `FACTS_HASH_ALWAYS` also hashes the engine's own files that are copied.
    pub hashing: MaybeUninit<FactsFileHashing>,
    /// Whether to return what would happen without changing anything.
    pub dry_run: MaybeUninit<bool>,
}

impl FactsPublishOptions {
    /// # Safety
    /// The fields must be initialized, but with any number.
    unsafe fn read(options: Option<&Self>) -> Result<PublishOptions, Failure> {
        Ok(PublishOptions {
            // SAFETY: forwarded from caller.
            edited_files: unsafe { read_option(options.map(|options| &options.edited_files)) }?,
            // SAFETY: forwarded from caller.
            hashing: unsafe { read_option(options.map(|options| &options.hashing)) }?,
            // SAFETY: forwarded from caller.
            dry_run: options.is_some_and(|options| unsafe { read_flag(options.dry_run) }),
        })
    }
}

/// What `facts_publish` did with a file.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsPublishStatus {
    /// It had the current content already.
    FactsPublishUnchanged = 0,
    FactsPublishAdded = 1,
    /// It had the content of an older version, or its name differed in case.
    FactsPublishReplaced = 2,
    /// The user edited it, and it has the current content now.
    FactsPublishOverwritten = 3,
    /// No current fact has it.
    FactsPublishDeleted = 4,
    /// The user edited it, and it is still there. It has no facts if none has it any longer.
    FactsPublishEdited = 5,
    /// Several facts have files with this name, or it is a file of another partition or fact kind.
    FactsPublishNameCollision = 6,
    /// See its error. If there was an older copy, it is still there.
    FactsPublishFailed = 7,
}

impl From<PublishStatus> for FactsPublishStatus {
    fn from(status: PublishStatus) -> Self {
        match status {
            PublishStatus::Unchanged => Self::FactsPublishUnchanged,
            PublishStatus::Added => Self::FactsPublishAdded,
            PublishStatus::Replaced => Self::FactsPublishReplaced,
            PublishStatus::Overwritten => Self::FactsPublishOverwritten,
            PublishStatus::Deleted => Self::FactsPublishDeleted,
            PublishStatus::Edited => Self::FactsPublishEdited,
            PublishStatus::NameCollision => Self::FactsPublishNameCollision,
            PublishStatus::Failed => Self::FactsPublishFailed,
        }
    }
}

/// Flags that say why the fact of a file may change. None are set if it is up to date.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsFreshness {
    /// The job that output it must run, or one that it depends on must. The fact can stay the same.
    FactsFreshnessJobMayRun = 1,
    /// The user entered it, and the jobs output something else since. See
    /// `facts_query_outdated_manual_entries`.
    FactsFreshnessOutdatedManualEntry = 2,
}

impl FactsFreshness {
    const fn bits(self) -> u32 {
        match self {
            Self::FactsFreshnessJobMayRun => 1,
            Self::FactsFreshnessOutdatedManualEntry => 2,
        }
    }

    fn flags_of(freshness: Freshness) -> MaybeUninit<Self> {
        let flag = |is_set: bool, flag: Self| if is_set { flag.bits() } else { 0 };
        combine_flags(
            flag(freshness.job_may_run, Self::FactsFreshnessJobMayRun)
                | flag(
                    freshness.is_outdated_manual_entry,
                    Self::FactsFreshnessOutdatedManualEntry,
                ),
        )
    }
}

/// Why a file could not be published or deleted.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsPublishError {
    /// Empty if there is no error.
    pub message: FactsText,
    pub os_error_code: FactsOsErrorCode,
}

impl FactsPublishError {
    fn new(error: Option<&PublishError>) -> Self {
        let message = error.map_or("", |error| error.message.as_str());
        Self {
            message: bytes_to_facts_text(message.as_bytes()),
            os_error_code: error
                .and_then(|error| error.cause.as_ref())
                .map_or(FactsOsErrorCode { value: 0 }, FactsOsErrorCode::from),
        }
    }
}

/// A file of an output folder that is, was or should be from a fact.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsPublishedFile {
    /// Path in the output folder, with `/` between its parts.
    pub path: FactsText,
    pub status: FactsPublishStatus,
    /// Any combination of them.
    pub freshness: MaybeUninit<FactsFreshness>,
    /// Has several only if their names collide. See `facts_get_published_fact`.
    pub fact_count: u32,
    /// Can also be set for a name collision, if a file could not be deleted.
    pub error: FactsPublishError,
}

/// What `facts_publish` did, owned by the caller and freed with `facts_publish_result_free`. It can be
/// read until its engine is closed, as `FactsData`.
pub struct FactsPublishResult {
    files: Vec<PublishedFile>,
    data: FactsData,
}

impl std::fmt::Debug for FactsPublishResult {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FactsPublishResult")
            .finish_non_exhaustive()
    }
}

impl FactsPublishResult {
    fn new(result: PublishResult, partition: &PartitionHandle) -> Result<Self, Failure> {
        let page = Page {
            row_sets: result.facts,
            report: None,
            next: Next::End,
        };
        let folders = partition.folders.clone();
        Ok(Self {
            files: result.files,
            data: FactsData::from_page(page, folders, Arc::clone(&partition.engine))?,
        })
    }

    fn file(&self, index: u32) -> Result<FactsPublishedFile, Failure> {
        let file = item_at(&self.files, index)?;
        Ok(FactsPublishedFile {
            path: bytes_to_facts_text(file.path.as_str().as_bytes()),
            status: file.status.into(),
            freshness: FactsFreshness::flags_of(file.freshness),
            fact_count: count_of(&file.facts)?,
            error: FactsPublishError::new(file.error.as_ref()),
        })
    }

    fn fact(&self, index: u32, fact_index: u32) -> Result<FactsRow, Failure> {
        let &RowPosition { batch, row } = item_at(&item_at(&self.files, index)?.facts, fact_index)?;
        let row_set = u32::try_from(batch)
            .map_err(|err| Failure::internal(format!("a row set number exceeds u32: {err}")))?;
        row_of(row_set, row)
    }
}

/// @brief Makes an output folder match the files of the current facts of a partition.
///
/// Files that the user edited or put there stay, unless `options` say otherwise. The older files that
/// no current fact has are deleted. A problem with one file does not stop the others: see the status of
/// each. If the call fails or is cancelled, the files that were copied by then stay, and the next call
/// does the rest.
///
/// The folder is created if it does not exist. A second call for the same folder waits for the first.
/// @param partition Open partition handle.
/// @param folder Output folder of the schema. The partition must have been opened with its path.
/// @param options How to publish, or NULL for the defaults.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] result Receives what was done. Free it with `facts_publish_result_free`.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success, though single files can have failed.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, or an option is unknown.
/// @retval FACTS_ERROR_INVALID_VALUE The folder is not declared, or the partition was opened without its
/// path.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` or `cancel` is invalid or closed.
/// @retval FACTS_ERROR_CANCELLED The operation was cancelled.
/// @retval FACTS_ERROR_ENGINE_FILE The output folder could not be used. Sets `data.file`.
/// @retval FACTS_ERROR_NEEDS_FILES_FOLDER The files folder is missing. Nothing was changed. `detail` holds
/// its path.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata or rows are damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_publish(
    partition: FactsPartition,
    folder: FactsOutputFolderId,
    options: Option<&FactsPublishOptions>,
    cancel: FactsCancel,
    result: Option<&mut MaybeUninit<*mut FactsPublishResult>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let result_out = result.ok_or_else(|| Failure::invalid_argument("`result` is NULL"))?;
        // SAFETY: C callers pass initialized options.
        let options = unsafe { FactsPublishOptions::read(options) }?;
        let handle = get_partition(partition)?;
        handle.run("facts_publish", cancel, |stopped| {
            let root = handle.folders.output.path_of(folder.into())?;
            // Others can use the engine whenever it is not read.
            let lock = (!options.dry_run)
                .then(|| PublishLock::take(&handle.folders.written, root, stopped))
                .transpose()?;
            let files = handle
                .engine
                .lock_state(stopped)?
                .engine_mut()?
                .files_to_publish(handle.partition_id, folder.into(), stopped)?;
            let compared = files.compare(root, options, stopped)?;
            let elsewhere = handle
                .engine
                .lock_state(stopped)?
                .engine_mut()?
                .recorded_elsewhere(&compared, stopped)?;
            let published = compared.publish(&elsewhere, stopped)?;
            drop(lock);
            let published = Box::new(FactsPublishResult::new(published, &handle)?);
            result_out.write(Box::into_raw(published));
            Ok(())
        })
    })
}

/// Does the work of a getter.
fn get<T>(
    result: Option<&FactsPublishResult>,
    value: Option<&mut MaybeUninit<T>>,
    null_message: &'static str,
    read: impl FnOnce(&FactsPublishResult) -> Result<T, Failure>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let result = result.ok_or_else(|| Failure::invalid_argument("`result` is NULL"))?;
        read_data(&result.data, value, null_message, |_| read(result))
    })
}

/// @brief Counts the files of a publish result.
/// @param result Result of `facts_publish`.
/// @param[out] count Receives the number of files.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `result` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_published_file_count(
    result: Option<&FactsPublishResult>,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    get(result, count, "`count` is NULL", |result| {
        count_of(&result.files)
    })
}

/// @brief Reads what was done with a file. Its texts stay valid until `result` is freed.
/// @param result Result of `facts_publish`.
/// @param index Which file, less than `facts_published_file_count`. They are in the order of their paths.
/// @param[out] file Receives the file.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `result` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_published_file(
    result: Option<&FactsPublishResult>,
    index: u32,
    file: Option<&mut MaybeUninit<FactsPublishedFile>>,
) -> FactsErrorCode {
    get(result, file, "`file` is NULL", |result| result.file(index))
}

/// @brief Finds one of the facts that have a file. `facts_row_set_kind` tells its kind.
/// @param result Result of `facts_publish`.
/// @param index Which file, less than `facts_published_file_count`.
/// @param fact_index Which fact of the file, less than its `fact_count`.
/// @param[out] fact Receives where the fact is in the data of `facts_publish_result_facts`.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `index` or `fact_index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `result` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_published_fact(
    result: Option<&FactsPublishResult>,
    index: u32,
    fact_index: u32,
    fact: Option<&mut MaybeUninit<FactsRow>>,
) -> FactsErrorCode {
    get(result, fact, "`fact` is NULL", |result| {
        result.fact(index, fact_index)
    })
}

/// @brief Returns the facts that the files of a publish result are from. Read them as those of a query.
/// @param result Result of `facts_publish`.
/// @param[out] data Receives the facts. They belong to `result` and are freed with it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `result` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_publish_result_facts(
    result: Option<&FactsPublishResult>,
    data: Option<&mut MaybeUninit<*const FactsData>>,
) -> FactsErrorCode {
    get(result, data, "`data` is NULL", |result| {
        Ok(std::ptr::from_ref(&result.data))
    })
}

/// @brief Frees a publish result and its facts. Passing NULL does nothing.
/// @param result Result to free, or NULL.
///
/// # Safety
/// `result` must be NULL or a live pointer returned by `facts_publish`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_publish_result_free(result: *mut FactsPublishResult) {
    if !result.is_null() {
        // SAFETY: caller guarantees `result` was allocated by `facts_publish` and is not freed twice.
        let _ = unsafe { Box::from_raw(result) };
    }
}

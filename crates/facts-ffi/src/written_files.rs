//! Writing the files of jobs and change sets.

use std::mem::MaybeUninit;
use std::path::Path;
use std::sync::Arc;

use facts_core::{CompletedFile, FileOrigin, FileWriter};

use crate::changes::FactsChangeSet;
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{FactsCancel, FactsChunk, NO_CANCEL};
use crate::runs::add_job_file;
use crate::types::{FactsAttemptId, FactsFileValue, text_as_bytes, text_as_str};

/// A file of a job or change set, while it is written and afterwards. Owned by the caller and freed with
/// `facts_file_writer_free`. Only one thread can use it at a time.
#[derive(Debug)]
pub struct FactsFileWriter {
    state: WriterState,
}

#[derive(Debug)]
enum WriterState {
    Writing(Box<FileWriter>),
    Completed(Arc<CompletedFile>),
    /// It could not be completed, so the file was deleted.
    Failed,
}

impl FactsFileWriter {
    fn give(state: WriterState, out: &mut MaybeUninit<*mut Self>) {
        out.write(Box::into_raw(Box::new(Self { state })));
    }
}

fn writer_out(
    writer: Option<&mut MaybeUninit<*mut FactsFileWriter>>,
) -> Result<&mut MaybeUninit<*mut FactsFileWriter>, Failure> {
    writer.ok_or_else(|| Failure::invalid_argument("`writer` is NULL"))
}

fn read_name(name: &FactsText) -> Result<&str, Failure> {
    // SAFETY: C callers pass a readable `FactsText` valid for the call.
    unsafe { text_as_str(*name, "`name.data` is NULL", "`name` is not valid UTF-8") }
}

/// Returns the path on disk of a file to copy.
fn source_path(source: &FactsFileValue) -> Result<&Path, Failure> {
    // SAFETY: C callers pass a readable `FactsText` valid for the call.
    let full_path = unsafe {
        text_as_str(
            source.full_path,
            "`source.full_path.data` is NULL",
            "`source.full_path` is not valid UTF-8",
        )
    }?;
    if !full_path.is_empty() {
        return Ok(Path::new(full_path));
    }
    // SAFETY: C callers pass a readable `FactsText` valid for the call.
    let folder = unsafe {
        text_as_str(
            source.folder,
            "`source.folder.data` is NULL",
            "`source.folder` is not valid UTF-8",
        )
    }?;
    Err(Failure::refused_input_file(folder))
}

/// @brief Creates a file for facts of a change set, which the caller then writes. Entries that are
/// added afterwards can have it.
/// @param changes Change set to update.
/// @param name Name of the file as UTF-8. It can be inside folders, such as `pages/1.png`. It must be
/// allowed on every system. Several files of a change set can have the same name.
/// @param[out] writer Receives the writer. The caller frees it with `facts_file_writer_free`.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or UTF-8.
/// @retval FACTS_ERROR_INVALID_VALUE The name is not allowed.
/// @retval FACTS_ERROR_INVALID_HANDLE The partition or engine of `changes` was closed.
/// @retval FACTS_ERROR_ALREADY_SAVED `changes` was already saved.
/// @retval FACTS_ERROR_NEEDS_FILES_FOLDER The files folder has disappeared. `detail` holds its path.
/// @retval FACTS_ERROR_ENGINE_FILE The file could not be created. `detail` holds the path.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_change_set_create_file(
    changes: Option<&mut FactsChangeSet>,
    name: FactsText,
    writer: Option<&mut MaybeUninit<*mut FactsFileWriter>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let changes = changes.ok_or_else(|| Failure::invalid_argument("`changes` is NULL"))?;
        let writer = writer_out(writer)?;
        let name = read_name(&name)?;
        changes.add_file("facts_change_set_create_file", NO_CANCEL, |files, _| {
            FactsFileWriter::give(WriterState::Writing(Box::new(files.create(name)?)), writer);
            Ok(())
        })
    })
}

/// @brief Copies the file of a fact for facts of a change set. Entries that are added afterwards can have
/// the copy.
/// @param changes Change set to update.
/// @param source The file, as `facts_get_file`, `facts_get_changed_file` or
/// `facts_file_writer_complete` returned it.
/// @param name Name of the copy as UTF-8, as for `facts_change_set_create_file`.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] writer Receives a writer that is already complete. The caller frees it with
/// `facts_file_writer_free`.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or UTF-8.
/// @retval FACTS_ERROR_INVALID_VALUE The name is not allowed.
/// @retval FACTS_ERROR_INVALID_HANDLE `cancel` is invalid, or the partition or engine of `changes` was
/// closed.
/// @retval FACTS_ERROR_ALREADY_SAVED `changes` was already saved.
/// @retval FACTS_ERROR_NEEDS_FILES_FOLDER The files folder has disappeared. `detail` holds its path.
/// @retval FACTS_ERROR_INPUT_FILE The input folder of `source` is not configured.
/// @retval FACTS_ERROR_ENGINE_FILE A file could not be read or written, or `source` is not as it was
/// recorded. `detail` holds the path.
/// @retval FACTS_ERROR_CANCELLED The call was cancelled.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_change_set_copy_file(
    changes: Option<&mut FactsChangeSet>,
    source: Option<&FactsFileValue>,
    name: FactsText,
    cancel: FactsCancel,
    writer: Option<&mut MaybeUninit<*mut FactsFileWriter>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let changes = changes.ok_or_else(|| Failure::invalid_argument("`changes` is NULL"))?;
        let source = source.ok_or_else(|| Failure::invalid_argument("`source` is NULL"))?;
        let writer = writer_out(writer)?;
        let name = read_name(&name)?;
        let path = source_path(source)?;
        changes.add_file("facts_change_set_copy_file", cancel, |files, stopped| {
            let copy = files.copy(path, source.file.hash.into(), name, stopped)?;
            FactsFileWriter::give(WriterState::Completed(copy), writer);
            Ok(())
        })
    })
}

/// @brief Creates a file for the result of a job, which the caller then writes. Many threads can create
/// files at once.
/// @param chunk Open chunk handle.
/// @param attempt Attempt of the job, from `facts_job_attempt`.
/// @param name Name of the file as UTF-8, as for `facts_change_set_create_file`. A job can use a name
/// only once, ignoring case.
/// @param[out] writer Receives the writer. The caller frees it with `facts_file_writer_free`.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or UTF-8.
/// @retval FACTS_ERROR_INVALID_VALUE The name is not allowed or was used before, or `attempt` is not in
/// the chunk.
/// @retval FACTS_ERROR_OUT_OF_ORDER The job already has a result or a failure.
/// @retval FACTS_ERROR_INVALID_HANDLE `chunk` is invalid or ended, or a parent was closed.
/// @retval FACTS_ERROR_NEEDS_FILES_FOLDER The files folder has disappeared. `detail` holds its path.
/// @retval FACTS_ERROR_ENGINE_FILE The file could not be created. `detail` holds the path.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_job_create_file(
    chunk: FactsChunk,
    attempt: FactsAttemptId,
    name: FactsText,
    writer: Option<&mut MaybeUninit<*mut FactsFileWriter>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let writer = writer_out(writer)?;
        let name = read_name(&name)?;
        add_job_file(
            chunk,
            attempt,
            "facts_job_create_file",
            NO_CANCEL,
            |files, _| {
                FactsFileWriter::give(WriterState::Writing(Box::new(files.create(name)?)), writer);
                Ok(())
            },
        )
    })
}

/// @brief Copies the file of a fact for the result of a job.
/// @param chunk Open chunk handle.
/// @param attempt Attempt of the job, from `facts_job_attempt`.
/// @param source The file, as for `facts_change_set_copy_file`.
/// @param name Name of the copy as UTF-8, as for `facts_job_create_file`.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] writer Receives a writer that is already complete. The caller frees it with
/// `facts_file_writer_free`.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or UTF-8.
/// @retval FACTS_ERROR_INVALID_VALUE The name is not allowed or was used before, or `attempt` is not in
/// the chunk.
/// @retval FACTS_ERROR_OUT_OF_ORDER The job already has a result or a failure.
/// @retval FACTS_ERROR_INVALID_HANDLE `chunk` is invalid or ended, `cancel` is invalid, or a parent was
/// closed.
/// @retval FACTS_ERROR_NEEDS_FILES_FOLDER The files folder has disappeared. `detail` holds its path.
/// @retval FACTS_ERROR_INPUT_FILE The input folder of `source` is not configured.
/// @retval FACTS_ERROR_ENGINE_FILE A file could not be read or written, or `source` is not as it was
/// recorded. `detail` holds the path.
/// @retval FACTS_ERROR_CANCELLED The call was cancelled.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_job_copy_file(
    chunk: FactsChunk,
    attempt: FactsAttemptId,
    source: Option<&FactsFileValue>,
    name: FactsText,
    cancel: FactsCancel,
    writer: Option<&mut MaybeUninit<*mut FactsFileWriter>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let source = source.ok_or_else(|| Failure::invalid_argument("`source` is NULL"))?;
        let writer = writer_out(writer)?;
        let name = read_name(&name)?;
        let path = source_path(source)?;
        add_job_file(
            chunk,
            attempt,
            "facts_job_copy_file",
            cancel,
            |files, stopped| {
                let copy = files.copy(path, source.file.hash.into(), name, stopped)?;
                FactsFileWriter::give(WriterState::Completed(copy), writer);
                Ok(())
            },
        )
    })
}

/// @brief Adds bytes at the end of a file. If this fails, the file cannot be completed any more.
/// @param writer Writer of a file that is not complete.
/// @param bytes The bytes to add.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_OUT_OF_ORDER The file is complete already, or cannot be written any more.
/// @retval FACTS_ERROR_ENGINE_FILE The file could not be written. `detail` holds the path.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_file_writer_write(
    writer: Option<&mut FactsFileWriter>,
    bytes: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let writer = writer.ok_or_else(|| Failure::invalid_argument("`writer` is NULL"))?;
        // SAFETY: C callers pass readable bytes valid for the call.
        let bytes = unsafe { text_as_bytes(bytes, "`bytes.data` is NULL") }?;
        match &mut writer.state {
            WriterState::Writing(file) => Ok(file.write(bytes)?),
            WriterState::Completed(_) => Err(Failure::out_of_order(
                "the file is complete already".to_owned(),
            )),
            WriterState::Failed => Err(could_not_complete()),
        }
    })
}

/// @brief Forces a file to disk. Afterwards it can be in facts of the job or change set that created it.
/// Calling this again returns the same.
/// @param writer Writer of the file.
/// @param[out] file Receives the file, for `facts_batch_set_file`. Its texts are valid until the
/// writer is freed.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_OUT_OF_ORDER An earlier call failed.
/// @retval FACTS_ERROR_ENGINE_FILE The file could not be written, and was deleted. `detail` holds the
/// path.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_file_writer_complete(
    writer: Option<&mut FactsFileWriter>,
    file: Option<&mut MaybeUninit<FactsFileValue>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let writer = writer.ok_or_else(|| Failure::invalid_argument("`writer` is NULL"))?;
        let file_out = file.ok_or_else(|| Failure::invalid_argument("`file` is NULL"))?;
        let completed = match std::mem::replace(&mut writer.state, WriterState::Failed) {
            WriterState::Writing(file) => file.complete()?,
            WriterState::Completed(file) => file,
            WriterState::Failed => return Err(could_not_complete()),
        };
        writer.state = WriterState::Completed(Arc::clone(&completed));
        let origin = FileOrigin::Written {
            by: completed.by,
            index: completed.index,
        };
        let full_path = completed
            .full_path
            .to_str()
            .ok_or_else(|| Failure::internal("a path is not valid Unicode".to_owned()))?;
        // The writer keeps the texts alive.
        file_out.write(FactsFileValue::new(
            (origin, &completed.path, completed.meta),
            full_path,
        ));
        Ok(())
    })
}

fn could_not_complete() -> Failure {
    Failure::out_of_order("the file was deleted, because completing it failed".to_owned())
}

/// @brief Frees a writer, and deletes its file if it is not complete. Passing NULL does nothing.
/// @param writer Writer to free, or NULL.
///
/// # Safety
/// `writer` must be NULL or a live pointer that a function of this library returned as a writer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_file_writer_free(writer: *mut FactsFileWriter) {
    if !writer.is_null() {
        // SAFETY: caller guarantees that `writer` came from `FactsFileWriter::give` and is not freed twice.
        let _ = unsafe { Box::from_raw(writer) };
    }
}

//! Input file metadata/hashing and standalone BLAKE3 hashing functions.

use std::mem::MaybeUninit;
use std::sync::{Arc, Mutex};

use facts_core::{FileHashing, FileOrigin, Hash, Hasher, InputFile, RelativePath};

use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{
    CLOSED_HASHER, FactsCancel, FactsHasher, FactsPartition, Gate, HASHERS, HasherHandle,
    get_hasher, get_partition, lock,
};
use crate::types::{
    FactsFile, FactsFileHashing, FactsHash, read_option, text_as_bytes, text_as_str,
};

/// How `facts_input_file` reads a file. All zero is the default.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsInputFileOptions {
    /// `FACTS_HASH_IF_SIZE_OR_TIME_CHANGED` returns the hash of a current fact that has the file
    /// with the same size and time.
    pub hashing: MaybeUninit<FactsFileHashing>,
}

/// @brief Reads metadata and computes the hash of a file inside a configured input folder.
///
/// If a current fact of the partition has the file with the same size and time, this returns the hash of
/// that fact and does not read the file, unless `options` say otherwise.
/// @param partition Open partition handle.
/// @param folder Declared input folder name as UTF-8.
/// @param path Relative file path inside `folder` as UTF-8.
/// @param options How to read the file, or NULL for the defaults.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] file Receives what `facts_batch_set_file` needs.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or UTF-8, or an option is unknown.
/// @retval FACTS_ERROR_INVALID_VALUE The folder is undeclared, or the path is unsafe.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` or `cancel` is invalid or closed.
/// @retval FACTS_ERROR_INPUT_FILE The folder is unconfigured or the file could not be read.
/// @retval FACTS_ERROR_CANCELLED The operation was cancelled.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata or rows are damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_file(
    partition: FactsPartition,
    folder: FactsText,
    path: FactsText,
    options: Option<&FactsInputFileOptions>,
    cancel: FactsCancel,
    file: Option<&mut MaybeUninit<FactsFile>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let file_out = file.ok_or_else(|| Failure::invalid_argument("`file` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let folder = unsafe {
            text_as_str(
                folder,
                "`folder.data` is NULL",
                "`folder` is not valid UTF-8",
            )
        }?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let path =
            unsafe { text_as_str(path, "`path.data` is NULL", "`path` is not valid UTF-8") }?;
        let path = RelativePath::new(path)?;
        // SAFETY: C callers pass initialized options.
        let hashing = unsafe { read_option(options.map(|options| &options.hashing)) }?;

        let partition = get_partition(partition)?;
        partition.run("facts_input_file", cancel, |stopped| {
            let root = partition
                .folders
                .input
                .path_of(folder)?
                .ok_or_else(|| Failure::refused_input_file(folder))?;
            let opened = InputFile::open(root, path)?;
            let known = match hashing {
                FileHashing::Always => Vec::new(),
                FileHashing::IfSizeOrTimeChanged => partition
                    .engine
                    .lock_state(stopped)?
                    .engine_mut()?
                    .known_input_files(partition.partition_id, folder, path)?,
            };
            // Hashing does not need the engine, which others can use meanwhile.
            let meta = match known.into_iter().find(|known| opened.matches(known)) {
                Some(known) => known,
                None => opened.hash(stopped)?,
            };
            file_out.write(FactsFile::new(FileOrigin::InputFolder(folder), meta));
            Ok(())
        })
    })
}

/// @brief Computes the BLAKE3-256 hash of `bytes`.
/// @param bytes Bytes to hash.
/// @param[out] hash Receives the resulting hash.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_hash(
    bytes: FactsText,
    hash: Option<&mut MaybeUninit<FactsHash>>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let hash_out = hash.ok_or_else(|| Failure::invalid_argument("`hash` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let data = unsafe { text_as_bytes(bytes, "`bytes.data` is NULL") }?;
        hash_out.write(Hash::of_bytes(data).into());
        Ok(())
    })
}

/// @brief Creates a streaming BLAKE3-256 hasher handle.
/// @param[out] hasher Receives the new hasher handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_hasher_create(
    hasher: Option<&mut MaybeUninit<FactsHasher>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let hasher_out = hasher.ok_or_else(|| Failure::invalid_argument("`hasher` is NULL"))?;
        let handle = Arc::new(HasherHandle {
            gate: Gate::new(),
            state: Mutex::new(Some(Hasher::new())),
        });
        let id = lock(&HASHERS)?.insert(handle)?;
        hasher_out.write(FactsHasher { id });
        Ok(())
    })
}

/// @brief Feeds more bytes into a streaming hasher.
/// @param hasher Hasher handle returned by `facts_hasher_create`.
/// @param bytes Bytes to hash.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or hasher was already finished.
/// @retval FACTS_ERROR_INVALID_HANDLE `hasher` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_hasher_update(
    hasher: FactsHasher,
    bytes: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let data = unsafe { text_as_bytes(bytes, "`bytes.data` is NULL") }?;
        get_hasher(hasher)?.run("facts_hasher_update", |state| {
            state
                .as_mut()
                .ok_or_else(|| Failure::invalid_argument("Hasher is already finished"))?
                .update(data);
            Ok(())
        })
    })
}

/// @brief Finalizes a streaming hasher and writes its hash. Close it afterwards with `facts_hasher_close`.
/// @param hasher Hasher handle returned by `facts_hasher_create`.
/// @param[out] hash Receives the resulting hash.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or hasher was already finished.
/// @retval FACTS_ERROR_INVALID_HANDLE `hasher` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_hasher_finish(
    hasher: FactsHasher,
    hash: Option<&mut MaybeUninit<FactsHash>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let hash_out = hash.ok_or_else(|| Failure::invalid_argument("`hash` is NULL"))?;
        get_hasher(hasher)?.run("facts_hasher_finish", |state| {
            let inner = state
                .take()
                .ok_or_else(|| Failure::invalid_argument("Hasher is already finished"))?;
            hash_out.write(inner.finish().into());
            Ok(())
        })
    })
}

/// @brief Closes a streaming hasher handle, after waiting for calls that still use it.
/// @param hasher Hasher handle to close.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_CALLS_RUNNING Calls were still running. The hasher is closed anyway.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `hasher` is invalid or already closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_hasher_close(
    hasher: FactsHasher,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let handle = get_hasher(hasher)?;
        let stopped = handle
            .gate
            .close()
            .ok_or_else(|| Failure::invalid_handle(CLOSED_HASHER))?;
        handle.gate.wait_until_idle();
        let _ = lock(&HASHERS)?.remove(hasher.id);
        stopped.refuse("Calls were still running when their hasher was closed")
    })
}

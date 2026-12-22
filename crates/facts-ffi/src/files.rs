//! Input file metadata/hashing and standalone BLAKE3 hashing functions.

use std::fs::File;
use std::io::Read as _;
use std::mem::MaybeUninit;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use facts_core::{Hash, Hasher};

use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{
    ActiveGate, FactsCancel, FactsHasher, FactsPartition, FolderLookup, HASHERS, HasherHandle,
    get_cancel_flag, get_hasher, get_partition, lock,
};
use crate::types::{FactsFile, FactsHash, system_time_to_ticks, text_as_bytes, text_as_str};

const HASH_CHUNK_SIZE: usize = 65_536;

/// @brief Reads metadata and computes the hash of a file inside a configured input folder.
/// @param partition Open partition handle.
/// @param folder Declared input folder name as UTF-8.
/// @param path Relative file path inside `folder` as UTF-8.
/// @param always_hash Must be 1. 0, to reuse the hash of an unchanged file, is not supported yet.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] file Receives the file size, modification time, and hash.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, UTF-8, `always_hash`, undeclared folder, or
/// unsafe path.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` or `cancel` is invalid or closed.
/// @retval FACTS_ERROR_INPUT_FILE The folder is unconfigured or the file could not be read.
/// @retval FACTS_ERROR_CANCELLED The operation was cancelled.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_file(
    partition: FactsPartition,
    folder: FactsText,
    path: FactsText,
    always_hash: u32,
    cancel: FactsCancel,
    file: Option<&mut MaybeUninit<FactsFile>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let file_out = file.ok_or_else(|| Failure::invalid_argument("`file` is NULL"))?;
        if always_hash != 1 {
            return Err(Failure::invalid_argument(
                "`always_hash` must be 1: reusing the hash of a file is not supported yet",
            ));
        }
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let folder = unsafe {
            text_as_str(
                folder,
                "`folder.data` is NULL",
                "`folder` is not valid UTF-8",
            )
        }?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let rel_path =
            unsafe { text_as_str(path, "`path.data` is NULL", "`path` is not valid UTF-8") }?;
        validate_relative_path(rel_path)?;

        let partition = get_partition(partition)?;
        guard::call_engine(&partition.engine, || {
            let _partition_guard = partition.gate.enter("Invalid or closed partition handle")?;
            let _engine_guard = partition
                .engine
                .gate
                .enter("Invalid or closed partition handle")?;
            let cancel_flag = get_cancel_flag(cancel)?;
            let default_cancel = AtomicBool::new(false);
            let flag = cancel_flag.as_deref().unwrap_or(&default_cancel);

            let root = match partition.folder_roots.find(folder) {
                FolderLookup::Undeclared => {
                    return Err(Failure::invalid_argument("Input folder is not declared"));
                }
                FolderLookup::Unconfigured => {
                    return Err(Failure::input_file(folder.to_owned()));
                }
                FolderLookup::Configured(root) => root,
            };

            let full_path = Path::new(root).join(rel_path);
            let full_path_str = full_path.to_string_lossy().into_owned();

            check_cancelled(flag)?;
            let canonical_root = std::fs::canonicalize(root)
                .map_err(|_io| Failure::input_file(full_path_str.clone()))?;
            let canonical_full = std::fs::canonicalize(&full_path)
                .map_err(|_io| Failure::input_file(full_path_str.clone()))?;
            if !canonical_full.starts_with(&canonical_root) {
                return Err(Failure::input_file(full_path_str));
            }
            let pre_metadata = std::fs::metadata(&canonical_full)
                .map_err(|_io| Failure::input_file(full_path_str.clone()))?;
            if !pre_metadata.is_file() {
                return Err(Failure::input_file(full_path_str));
            }

            let mut handle = match File::open(&canonical_full) {
                Ok(file) => file,
                Err(_io) => return Err(Failure::input_file(full_path_str)),
            };
            let facts_file = hash_input_file(&mut handle, &full_path_str, flag)?;
            file_out.write(facts_file);
            Ok(())
        })
    })
}

fn read_file_stamp(file: &File, full_path: &str) -> Result<(i64, facts_core::Timestamp), Failure> {
    let metadata = file
        .metadata()
        .map_err(|_io| Failure::input_file(full_path.to_owned()))?;
    if !metadata.is_file() {
        return Err(Failure::input_file(full_path.to_owned()));
    }
    let size = i64::try_from(metadata.len())
        .ok()
        .ok_or_else(|| Failure::input_file(full_path.to_owned()))?;
    let modified = metadata
        .modified()
        .map_err(|_io| Failure::input_file(full_path.to_owned()))?;
    let modified_at =
        system_time_to_ticks(modified).map_err(|_err| Failure::input_file(full_path.to_owned()))?;
    Ok((size, modified_at))
}

fn hash_input_file(
    handle: &mut File,
    full_path: &str,
    flag: &AtomicBool,
) -> Result<FactsFile, Failure> {
    let (size, modified_at) = read_file_stamp(handle, full_path)?;

    let mut hasher = Hasher::new();
    let mut buf = vec![0u8; HASH_CHUNK_SIZE];
    let mut total_read: i64 = 0;
    loop {
        check_cancelled(flag)?;
        let read = match handle.read(&mut buf) {
            Ok(read) => read,
            Err(io) if io.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_io) => return Err(Failure::input_file(full_path.to_owned())),
        };
        if read == 0 {
            break;
        }
        let read_i64 = i64::try_from(read)
            .ok()
            .ok_or_else(|| Failure::input_file(full_path.to_owned()))?;
        total_read = total_read
            .checked_add(read_i64)
            .ok_or_else(|| Failure::input_file(full_path.to_owned()))?;
        let chunk = buf
            .get(..read)
            .ok_or_else(|| Failure::internal("read length exceeded buffer".to_owned()))?;
        hasher.update(chunk);
    }

    let (post_size, post_modified_at) = read_file_stamp(handle, full_path)?;
    if post_size != size || total_read != size || post_modified_at != modified_at {
        return Err(Failure::input_file(full_path.to_owned()));
    }

    Ok(FactsFile {
        size,
        modified_at: modified_at.into(),
        hash: hasher.finish().into(),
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
            gate: ActiveGate::new(),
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
        let handle = get_hasher(hasher)?;
        let _guard = handle.gate.enter("Invalid or closed hasher handle")?;
        let mut state = lock(&handle.state)?;
        let inner = state
            .as_mut()
            .ok_or_else(|| Failure::invalid_argument("Hasher is already finished"))?;
        inner.update(data);
        Ok(())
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
        let handle = get_hasher(hasher)?;
        let _guard = handle.gate.enter("Invalid or closed hasher handle")?;
        let inner = lock(&handle.state)?
            .take()
            .ok_or_else(|| Failure::invalid_argument("Hasher is already finished"))?;
        hash_out.write(inner.finish().into());
        Ok(())
    })
}

/// @brief Closes a streaming hasher handle.
/// @param hasher Hasher handle to close.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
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
        let handle = lock(&HASHERS)?
            .get(hasher.id)
            .ok_or_else(|| Failure::invalid_handle("Invalid or closed hasher handle"))?;
        if !handle.gate.begin_close() {
            return Err(Failure::invalid_handle("Invalid or closed hasher handle"));
        }
        handle.gate.wait_idle()?;
        let _ = lock(&HASHERS)?.remove(hasher.id);
        Ok(())
    })
}

pub(crate) fn validate_relative_path(path: &str) -> Result<(), Failure> {
    if path.is_empty() {
        return Err(Failure::invalid_argument("`path` must not be empty"));
    }
    if path.contains('\0') {
        return Err(Failure::invalid_argument(
            "`path` must not contain NUL bytes",
        ));
    }
    if path.contains('\\') {
        return Err(Failure::invalid_argument(
            "`path` must use '/' separators and not contain backslashes",
        ));
    }
    if path.starts_with('/') || path.ends_with('/') {
        return Err(Failure::invalid_argument(
            "`path` must be a normalized relative path without leading or trailing '/'",
        ));
    }
    if let [first, second, ..] = path.as_bytes()
        && first.is_ascii_alphabetic()
        && *second == b':'
    {
        return Err(Failure::invalid_argument(
            "`path` must not start with a drive-letter prefix",
        ));
    }
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(Failure::invalid_argument(
                "`path` must be a normalized relative path without '.', '..', or empty segments",
            ));
        }
    }
    Ok(())
}

fn check_cancelled(flag: &AtomicBool) -> Result<(), Failure> {
    if flag.load(Ordering::Acquire) {
        return Err(Failure::cancelled());
    }
    Ok(())
}

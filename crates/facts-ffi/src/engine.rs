//! Engine lifecycle, schema id lookups, cancellation handles, and partitions.

use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use facts_core::{Engine, KindId, PartitionMode};
use facts_sqlite::{OpenMode, SqliteDatabase};

use crate::batch::FactsBatch;
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{
    CANCELS, CancelHandle, ENGINES, EngineHandle, EngineState, FactsCancel, FactsEngine,
    FactsPartition, PARTITIONS, PartitionHandle, QUERIES, get_engine, lock,
};
use crate::schema::FactsSchema;
use crate::types::{FactsOpenMode, FactsPartitionMode, text_as_str};

/// @brief Opens or creates a FactsLib database and returns an engine handle.
/// @param path Database file path as UTF-8, or `:memory:`.
/// @param password Encryption password as UTF-8, or empty for none.
/// @param mode Whether to create a missing database file.
/// @param busy_timeout_ms SQLite busy timeout in milliseconds.
/// @param shuffle_seed 0 for arbitrary set order, or a fixed seed for deterministic tests.
/// @param schema Declared schema for this engine. Copied during the call.
/// @param[out] engine Receives the opened engine handle.
/// @param[out] needs_migrate Receives 1 if `facts_migrate` must be called before use, else 0.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, path, or UTF-8.
/// @retval FACTS_ERROR_INVALID_DECLARATION The schema is invalid.
/// @retval FACTS_ERROR_SQLITE_TOO_OLD The host's SQLite was refused.
/// @retval FACTS_ERROR_DATABASE Opening SQLite failed. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored schema metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_open(
    path: FactsText,
    password: FactsText,
    mode: FactsOpenMode,
    busy_timeout_ms: u32,
    shuffle_seed: u64,
    schema: Option<&FactsSchema>,
    engine: Option<&mut MaybeUninit<FactsEngine>>,
    needs_migrate: Option<&mut MaybeUninit<u32>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let engine_out = engine.ok_or_else(|| Failure::invalid_argument("`engine` is NULL"))?;
        let needs_migrate_out =
            needs_migrate.ok_or_else(|| Failure::invalid_argument("`needs_migrate` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let path =
            unsafe { text_as_str(path, "`path.data` is NULL", "`path` is not valid UTF-8") }?;
        if path.is_empty() {
            return Err(Failure::invalid_argument("`path` must not be empty"));
        }
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let password = unsafe {
            text_as_str(
                password,
                "`password.data` is NULL",
                "`password` is not valid UTF-8",
            )
        }?;

        if facts_sqlite_init::info()?.is_none() {
            facts_sqlite_init::use_bundled()?;
        }

        let open_mode = match mode {
            FactsOpenMode::FactsOpenOrCreate => OpenMode::OpenOrCreate,
            FactsOpenMode::FactsOpenExisting => OpenMode::OpenExisting,
        };
        let db = SqliteDatabase::open(path, password, open_mode, busy_timeout_ms)?;
        let core_engine = Engine::open(db, schema.inner.clone())?;
        let migrate_flag = u32::from(core_engine.needs_migration());

        let handle = Arc::new(EngineHandle {
            state: Mutex::new(EngineState {
                open: true,
                engine: core_engine,
                shuffle_seed,
                child_partitions: Vec::new(),
                child_queries: Vec::new(),
            }),
        });
        let id = lock(&ENGINES)?.insert(handle)?;
        engine_out.write(FactsEngine { id });
        needs_migrate_out.write(migrate_flag);
        Ok(())
    })
}

/// @brief Closes an engine and invalidates all partitions and queries opened from it.
/// @param engine Engine handle to close.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or already closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_close(
    engine: FactsEngine,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let handle = lock(&ENGINES)?
            .remove(engine.id)
            .ok_or_else(|| Failure::invalid_handle("Invalid or closed engine handle"))?;

        let (child_partitions, child_queries) = {
            let mut state = lock(&handle.state)?;
            state.open = false;
            (
                std::mem::take(&mut state.child_partitions),
                std::mem::take(&mut state.child_queries),
            )
        };

        for partition_id in child_partitions {
            if let Some(partition) = lock(&PARTITIONS)?.remove(partition_id) {
                partition.open.store(false, Ordering::Release);
            }
        }
        for (query_id, _) in child_queries {
            let _ = lock(&QUERIES)?.remove(query_id);
        }
        Ok(())
    })
}

/// @brief Migrates the database to match the schema the engine was opened with.
/// @param engine Open engine handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_MIGRATION_REFUSED Saved schema differs from the requested schema.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored schema metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_migrate(
    engine: FactsEngine,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let handle = get_engine(engine)?;
        let mut state = lock(&handle.state)?;
        if !state.open {
            return Err(Failure::invalid_handle("Invalid or closed engine handle"));
        }
        state.engine.migrate()?;
        Ok(())
    })
}

/// @brief Looks up a fact kind number by name.
/// @param engine Open engine handle.
/// @param name Fact kind name as UTF-8.
/// @param[out] kind Receives the kind number.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, UTF-8, or unknown kind name.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_kind_id(
    engine: FactsEngine,
    name: FactsText,
    kind: Option<&mut MaybeUninit<u32>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let kind_out = kind.ok_or_else(|| Failure::invalid_argument("`kind` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let name =
            unsafe { text_as_str(name, "`name.data` is NULL", "`name` is not valid UTF-8") }?;
        let handle = get_engine(engine)?;
        let state = lock(&handle.state)?;
        if !state.open {
            return Err(Failure::invalid_handle("Invalid or closed engine handle"));
        }
        let id = state
            .engine
            .schema()
            .kind_id(name)
            .ok_or_else(|| Failure::invalid_argument("Unknown kind name"))?;
        kind_out.write(id.0);
        Ok(())
    })
}

/// @brief Looks up a property number on a fact kind by name.
/// @param engine Open engine handle.
/// @param kind Fact kind number.
/// @param name Property name as UTF-8.
/// @param[out] property Receives the property number.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, UTF-8, kind, or property name.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_property_id(
    engine: FactsEngine,
    kind: u32,
    name: FactsText,
    property: Option<&mut MaybeUninit<u32>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let prop_out = property.ok_or_else(|| Failure::invalid_argument("`property` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let name =
            unsafe { text_as_str(name, "`name.data` is NULL", "`name` is not valid UTF-8") }?;
        let handle = get_engine(engine)?;
        let state = lock(&handle.state)?;
        if !state.open {
            return Err(Failure::invalid_handle("Invalid or closed engine handle"));
        }
        let id = state
            .engine
            .schema()
            .property_id(KindId(kind), name)
            .ok_or_else(|| Failure::invalid_argument("Unknown kind or property name"))?;
        prop_out.write(id.0);
        Ok(())
    })
}

/// @brief Creates a cancellation handle that can be passed to cancellable operations.
/// @param[out] cancel Receives the new cancellation handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_cancel_create(
    cancel: Option<&mut MaybeUninit<FactsCancel>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let cancel_out = cancel.ok_or_else(|| Failure::invalid_argument("`cancel` is NULL"))?;
        let handle = Arc::new(CancelHandle {
            flag: Arc::new(AtomicBool::new(false)),
        });
        let id = lock(&CANCELS)?.insert(handle)?;
        cancel_out.write(FactsCancel { id });
        Ok(())
    })
}

/// @brief Requests cancellation for operations using `cancel`.
/// @param cancel Cancellation handle returned by `facts_cancel_create`.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `cancel` is 0, invalid, or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_cancel(
    cancel: FactsCancel,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let handle = lock(&CANCELS)?
            .get(cancel.id)
            .ok_or_else(|| Failure::invalid_handle("Invalid or closed cancel handle"))?;
        handle.flag.store(true, Ordering::Release);
        Ok(())
    })
}

/// @brief Closes a cancellation handle.
/// @param cancel Cancellation handle to close.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `cancel` is 0, invalid, or already closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_cancel_close(
    cancel: FactsCancel,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let _ = lock(&CANCELS)?
            .remove(cancel.id)
            .ok_or_else(|| Failure::invalid_handle("Invalid or closed cancel handle"))?;
        Ok(())
    })
}

/// @brief Opens or creates a partition matching `key`.
/// @param engine Open engine handle.
/// @param key Batch containing exactly one row of `FACTS_PARTITION_KEY`.
/// @param mode Whether the partition must exist, be new, or either.
/// @param folders Input folder root paths in schema order. Empty entries mark unconfigured folders.
/// @param folder_count Number of entries in `folders`. Must match the schema's input folder count.
/// @param[out] partition Receives the opened partition handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, folder count, or UTF-8.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_INVALID_VALUE `key` is invalid.
/// @retval FACTS_ERROR_NEEDS_MIGRATION `facts_migrate` has not been called yet.
/// @retval FACTS_ERROR_PARTITION_NOT_FOUND Partition does not exist for `FACTS_PARTITION_OPEN`.
/// @retval FACTS_ERROR_PARTITION_EXISTS Partition already exists for `FACTS_PARTITION_CREATE`.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
///
/// # Safety
/// If `folder_count > 0`, `folders` must point to `folder_count` readable `FactsText` values.
#[must_use]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_partition_open(
    engine: FactsEngine,
    key: Option<&FactsBatch>,
    mode: FactsPartitionMode,
    folders: *const FactsText,
    folder_count: u32,
    partition: Option<&mut MaybeUninit<FactsPartition>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let key = key.ok_or_else(|| Failure::invalid_argument("`key` is NULL"))?;
        let partition_out =
            partition.ok_or_else(|| Failure::invalid_argument("`partition` is NULL"))?;
        let folder_count_usize = usize::try_from(folder_count)
            .ok()
            .ok_or_else(|| Failure::invalid_argument("`folder_count` is out of range"))?;
        let folder_texts: &[FactsText] = if folder_count_usize == 0 {
            &[]
        } else {
            if folders.is_null() {
                return Err(Failure::invalid_argument("`folders` is NULL"));
            }
            // SAFETY: caller guarantees `folders` points to `folder_count` readable `FactsText` items.
            unsafe { std::slice::from_raw_parts(folders, folder_count_usize) }
        };

        let partition_mode = match mode {
            FactsPartitionMode::FactsPartitionOpen => PartitionMode::Open,
            FactsPartitionMode::FactsPartitionCreate => PartitionMode::Create,
            FactsPartitionMode::FactsPartitionOpenOrCreate => PartitionMode::OpenOrCreate,
        };

        let engine_handle = get_engine(engine)?;
        let (partition_id, folder_roots) = {
            let mut state = lock(&engine_handle.state)?;
            if !state.open {
                return Err(Failure::invalid_handle("Invalid or closed engine handle"));
            }
            let declared_folders = state.engine.schema().input_folders();
            if folder_texts.len() != declared_folders.len() {
                return Err(Failure::invalid_argument(
                    "`folder_count` does not match the schema's input folders",
                ));
            }
            let mut roots = Vec::with_capacity(declared_folders.len());
            for (folder_name, text) in declared_folders.iter().zip(folder_texts.iter()) {
                let root = if text.length == 0 {
                    None
                } else {
                    // SAFETY: C callers pass readable `FactsText` entries valid for the call.
                    let path = unsafe {
                        text_as_str(
                            *text,
                            "`folders[i].data` is NULL",
                            "`folders[i]` is not valid UTF-8",
                        )
                    }?;
                    Some(path.to_owned())
                };
                roots.push((folder_name.clone(), root));
            }
            let id = state.engine.open_partition(&key.inner, partition_mode)?;
            (id, roots)
        };

        let handle = Arc::new(PartitionHandle {
            engine: Arc::clone(&engine_handle),
            partition_id,
            folder_roots,
            open: AtomicBool::new(true),
        });
        let id = lock(&PARTITIONS)?.insert(handle)?;
        {
            let mut state = lock(&engine_handle.state)?;
            if !state.open {
                drop(state);
                let _ = lock(&PARTITIONS)?.remove(id);
                return Err(Failure::invalid_handle("Invalid or closed engine handle"));
            }
            state.child_partitions.push(id);
        }
        partition_out.write(FactsPartition { id });
        Ok(())
    })
}

/// @brief Closes a partition handle.
/// @param partition Partition handle to close.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid, closed, or its engine was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_partition_close(
    partition: FactsPartition,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let handle = lock(&PARTITIONS)?
            .remove(partition.id)
            .ok_or_else(|| Failure::invalid_handle("Invalid or closed partition handle"))?;
        let was_open = handle.open.swap(false, Ordering::AcqRel);
        if !was_open {
            return Err(Failure::invalid_handle(
                "Invalid or closed partition handle",
            ));
        }
        let removed_queries = {
            let mut state = lock(&handle.engine.state)?;
            state.child_partitions.retain(|&id| id != partition.id);
            let mut removed = Vec::new();
            state.child_queries.retain(|&(query_id, part_id)| {
                if part_id == partition.id {
                    removed.push(query_id);
                    false
                } else {
                    true
                }
            });
            removed
        };
        for query_id in removed_queries {
            let _ = lock(&QUERIES)?.remove(query_id);
        }
        Ok(())
    })
}

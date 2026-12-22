//! Engine lifecycle, schema id lookups, cancellation handles, and partitions.

use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use facts_core::{Engine, KindId, PartitionMode};
use facts_sqlite::{OpenMode, OpenOptions, SqliteDatabase};

use crate::batch::FactsBatch;
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{
    ActiveGate, CANCELS, CancelHandle, ENGINES, EngineHandle, EngineState, FactsCancel,
    FactsEngine, FactsPartition, FolderRoots, PARTITIONS, PartitionHandle, QUERIES, get_engine,
    lock, lock_recover,
};
use crate::schema::FactsSchema;
use crate::types::{FactsOpenMode, FactsPartitionMode, read_enum, text_as_str};

/// The database that `facts_open` opens, and how. Only `path` must be set: the others can be zero.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsOpenOptions {
    /// Path of the database file as UTF-8, or `:memory:`.
    pub path: FactsText,
    /// Must be empty: databases with a password are not supported yet.
    pub password: FactsText,
    /// Name of the SQLite VFS as UTF-8. Empty for SQLite's default.
    pub vfs: FactsText,
    /// Whether to create a missing database file.
    pub mode: MaybeUninit<FactsOpenMode>,
    /// How many milliseconds to wait for locks, at most `INT32_MAX`. 0 does not wait.
    pub busy_timeout_ms: u32,
}

impl FactsOpenOptions {
    /// Checks the options and borrows their texts.
    ///
    /// # Safety
    /// The options must be initialized, and their texts valid for reading for `'a`.
    unsafe fn read<'a>(&self) -> Result<OpenOptions<'a>, Failure> {
        // SAFETY: forwarded from caller.
        let mode = match unsafe { read_enum(&self.mode) }? {
            FactsOpenMode::FactsOpenOrCreate => OpenMode::OpenOrCreate,
            FactsOpenMode::FactsOpenExisting => OpenMode::OpenExisting,
        };
        if i32::try_from(self.busy_timeout_ms).is_err() {
            return Err(Failure::invalid_argument(
                "`busy_timeout_ms` is out of range",
            ));
        }
        // SAFETY: forwarded from caller.
        let path = unsafe {
            text_as_str(
                self.path,
                "`path.data` is NULL",
                "`path` is not valid UTF-8",
            )
        }?;
        if path.is_empty() {
            return Err(Failure::invalid_argument("`path` must not be empty"));
        }
        if path.contains('\0') {
            return Err(Failure::invalid_argument(
                "`path` must not contain NUL bytes",
            ));
        }
        // SAFETY: forwarded from caller.
        let vfs =
            unsafe { text_as_str(self.vfs, "`vfs.data` is NULL", "`vfs` is not valid UTF-8") }?;
        if vfs.contains('\0') {
            return Err(Failure::invalid_argument(
                "`vfs` must not contain NUL bytes",
            ));
        }
        // SAFETY: forwarded from caller.
        let password = unsafe {
            text_as_str(
                self.password,
                "`password.data` is NULL",
                "`password` is not valid UTF-8",
            )
        }?;
        if !password.is_empty() {
            return Err(Failure::invalid_argument(
                "Databases with a password are not supported yet",
            ));
        }
        Ok(OpenOptions {
            path,
            password,
            vfs: (!vfs.is_empty()).then_some(vfs),
            mode,
            busy_timeout: Duration::from_millis(self.busy_timeout_ms.into()),
        })
    }
}

/// @brief Opens or creates a FactsLib database and returns an engine handle.
/// @param options The database and how to open it. Read during the call only.
/// @param schema Declared schema for this engine. Copied during the call.
/// @param[out] engine Receives the opened engine handle.
/// @param[out] needs_migrate Receives 1 if `facts_migrate` must be called before use, else 0.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `options` has an invalid value.
/// @retval FACTS_ERROR_INVALID_DECLARATION The schema is invalid.
/// @retval FACTS_ERROR_SQLITE_TOO_OLD The host's SQLite was refused.
/// @retval FACTS_ERROR_DATABASE Opening SQLite failed. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored schema metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_open(
    options: Option<&FactsOpenOptions>,
    schema: Option<&FactsSchema>,
    engine: Option<&mut MaybeUninit<FactsEngine>>,
    needs_migrate: Option<&mut MaybeUninit<u32>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let options = options.ok_or_else(|| Failure::invalid_argument("`options` is NULL"))?;
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let engine_out = engine.ok_or_else(|| Failure::invalid_argument("`engine` is NULL"))?;
        let needs_migrate_out =
            needs_migrate.ok_or_else(|| Failure::invalid_argument("`needs_migrate` is NULL"))?;
        // SAFETY: C callers pass initialized options whose texts are valid for the call.
        let options = unsafe { options.read() }?;
        // The engine checks this again, but only after the database file is created.
        schema.inner.validate_keys_present()?;

        match facts_sqlite_init::use_bundled() {
            Ok(()) | Err(facts_sqlite_init::UseBundledError::HostChosen) => {}
            Err(err) => return Err(err.into()),
        }

        let db = SqliteDatabase::open(&options)?;
        let core_engine = Engine::open(db, Arc::new(schema.inner.clone()))?;
        let migrate_flag = u32::from(core_engine.needs_migration());

        let handle = Arc::new(EngineHandle {
            poisoned: AtomicBool::new(false),
            gate: ActiveGate::new(),
            state: Mutex::new(EngineState {
                open: true,
                engine: Some(core_engine),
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

/// @brief Closes an engine and everything that came from it.
///
/// Its partitions and queries become invalid. Using its `FactsData` or saving its change sets then
/// fails with `FACTS_ERROR_INVALID_HANDLE`, but the caller still frees them.
///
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
        // Bypass `guard::call_engine` and recover poisoned mutexes so closing always tears down
        // the engine, its SQLite handle, and all child handles.
        let handle = lock_recover(&ENGINES)
            .get(engine.id)
            .ok_or_else(|| Failure::invalid_handle("Invalid or closed engine handle"))?;
        if !handle.gate.begin_close() {
            return Err(Failure::invalid_handle("Invalid or closed engine handle"));
        }

        let (mut all_partitions, mut all_queries) = {
            let mut state = lock_recover(&handle.state);
            (
                std::mem::take(&mut state.child_partitions),
                std::mem::take(&mut state.child_queries),
            )
        };

        for (_, _, query) in &all_queries {
            let _ = query.gate.begin_close();
        }
        for (_, partition) in &all_partitions {
            let _ = partition.gate.begin_close();
        }
        for (_, _, query) in &all_queries {
            query.gate.wait_idle_recover();
        }
        for (_, partition) in &all_partitions {
            partition.gate.wait_idle_recover();
        }
        handle.gate.wait_idle_recover();

        // Drain any children registered by operations that entered the engine gate before closing,
        // and take ownership of the SQLite engine so it drops even if a FactsChangeSet stays alive.
        let (extra_partitions, extra_queries, dropped_engine) = {
            let mut state = lock_recover(&handle.state);
            state.open = false;
            (
                std::mem::take(&mut state.child_partitions),
                std::mem::take(&mut state.child_queries),
                state.engine.take(),
            )
        };
        for (_, _, query) in &extra_queries {
            let _ = query.gate.begin_close();
        }
        for (_, partition) in &extra_partitions {
            let _ = partition.gate.begin_close();
        }
        for (_, _, query) in &extra_queries {
            query.gate.wait_idle_recover();
        }
        for (_, partition) in &extra_partitions {
            partition.gate.wait_idle_recover();
        }
        all_partitions.extend(extra_partitions);
        all_queries.extend(extra_queries);

        for (query_id, _, _) in all_queries {
            let _ = lock_recover(&QUERIES).remove(query_id);
        }
        for (partition_id, _) in all_partitions {
            let _ = lock_recover(&PARTITIONS).remove(partition_id);
        }
        let _ = lock_recover(&ENGINES).remove(engine.id);
        drop(dropped_engine);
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
        guard::call_engine(&handle, || {
            let _guard = handle.gate.enter("Invalid or closed engine handle")?;
            let mut state = lock(&handle.state)?;
            state.engine_mut()?.migrate()?;
            Ok(())
        })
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
        guard::call_engine(&handle, || {
            let _guard = handle.gate.enter("Invalid or closed engine handle")?;
            let state = lock(&handle.state)?;
            let id = state
                .engine()?
                .schema()
                .kind_id(name)
                .ok_or_else(|| Failure::invalid_argument("Unknown kind name"))?;
            kind_out.write(id.0);
            Ok(())
        })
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
        guard::call_engine(&handle, || {
            let _guard = handle.gate.enter("Invalid or closed engine handle")?;
            let state = lock(&handle.state)?;
            let id = state
                .engine()?
                .schema()
                .property_id(KindId(kind), name)
                .ok_or_else(|| Failure::invalid_argument("Unknown kind or property name"))?;
            prop_out.write(id.0);
            Ok(())
        })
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
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, folder count, UTF-8, or unknown `mode`.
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
    mode: MaybeUninit<FactsPartitionMode>,
    folders: *const FactsText,
    folder_count: u32,
    partition: Option<&mut MaybeUninit<FactsPartition>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let key = key.ok_or_else(|| Failure::invalid_argument("`key` is NULL"))?;
        let partition_out =
            partition.ok_or_else(|| Failure::invalid_argument("`partition` is NULL"))?;
        // SAFETY: C callers pass a number.
        let mode = unsafe { read_enum(&mode) }?;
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
        guard::call_engine(&engine_handle, || {
            let _engine_guard = engine_handle
                .gate
                .enter("Invalid or closed engine handle")?;
            let (partition_id, folder_roots) = {
                let mut state = lock(&engine_handle.state)?;
                let core_engine = state.engine_mut()?;
                let declared_folders = core_engine.schema().input_folders();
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
                        if path.contains('\0') {
                            return Err(Failure::invalid_argument(
                                "`folders[i]` must not contain NUL bytes",
                            ));
                        }
                        Some(path.to_owned())
                    };
                    roots.push((folder_name.clone(), root));
                }
                let id = core_engine.open_partition(&key.inner, partition_mode)?;
                (id, FolderRoots(roots))
            };

            let handle = Arc::new(PartitionHandle {
                engine: Arc::clone(&engine_handle),
                partition_id,
                folder_roots,
                gate: ActiveGate::new(),
            });
            let handle_ref = Arc::clone(&handle);
            let id = lock(&PARTITIONS)?.insert(handle)?;
            {
                let mut state = lock(&engine_handle.state)?;
                if !state.open {
                    drop(state);
                    let _ = lock(&PARTITIONS)?.remove(id);
                    return Err(Failure::invalid_handle("Invalid or closed engine handle"));
                }
                state.child_partitions.push((id, handle_ref));
            }
            partition_out.write(FactsPartition { id });
            Ok(())
        })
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
        // Bypass `guard::call_engine` and recover poisoned mutexes so closing a child of a
        // poisoned engine still cleans up its handles.
        let handle = lock_recover(&PARTITIONS)
            .get(partition.id)
            .ok_or_else(|| Failure::invalid_handle("Invalid or closed partition handle"))?;
        if handle.engine.gate.is_closing() {
            return Err(Failure::invalid_handle(
                "Invalid or closed partition handle",
            ));
        }
        if !handle.gate.begin_close() {
            return Err(Failure::invalid_handle(
                "Invalid or closed partition handle",
            ));
        }

        let matching_queries = clone_partition_queries(&handle.engine, partition.id);
        close_queries(&matching_queries);
        remove_partition_queries(&handle.engine, &matching_queries);
        handle.gate.wait_idle_recover();

        // Remove the partition from its engine and drain any query opened before closing began.
        let straggler_queries = clone_partition_queries(&handle.engine, partition.id);
        close_queries(&straggler_queries);
        {
            let mut state = lock_recover(&handle.engine.state);
            state.child_partitions.retain(|&(id, _)| id != partition.id);
            retain_out_queries(&mut state, &straggler_queries);
        }
        let _ = lock_recover(&PARTITIONS).remove(partition.id);
        Ok(())
    })
}

fn clone_partition_queries(
    engine: &EngineHandle,
    partition_id: u64,
) -> Vec<(u64, Arc<crate::handles::QueryHandle>)> {
    let state = lock_recover(&engine.state);
    state
        .child_queries
        .iter()
        .filter(|(_, part_id, _)| *part_id == partition_id)
        .map(|(query_id, _, query_handle)| (*query_id, Arc::clone(query_handle)))
        .collect()
}

fn remove_partition_queries(
    engine: &EngineHandle,
    closed: &[(u64, Arc<crate::handles::QueryHandle>)],
) {
    if closed.is_empty() {
        return;
    }
    let mut state = lock_recover(&engine.state);
    retain_out_queries(&mut state, closed);
}

fn retain_out_queries(state: &mut EngineState, closed: &[(u64, Arc<crate::handles::QueryHandle>)]) {
    state
        .child_queries
        .retain(|&(id, _, _)| !closed.iter().any(|&(closed_id, _)| closed_id == id));
}

fn close_queries(queries: &[(u64, Arc<crate::handles::QueryHandle>)]) {
    for (_, query) in queries {
        let _ = query.gate.begin_close();
    }
    for (query_id, query) in queries {
        query.gate.wait_idle_recover();
        let _ = lock_recover(&QUERIES).remove(*query_id);
    }
}

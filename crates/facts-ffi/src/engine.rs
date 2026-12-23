//! Engine lifecycle, schema id lookups, cancellation handles, and partitions.

use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use facts_core::{Engine, KindId, PartitionMode};
use facts_sqlite::{OpenMode, OpenOptions, SqliteDatabase};

use crate::batch::FactsBatch;
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{
    CANCELS, CLOSED_ENGINE, CLOSED_PARTITION, CancelHandle, ENGINES, EngineHandle, EngineState,
    FactsCancel, FactsEngine, FactsPartition, FolderRoots, Gate, PARTITIONS, PartitionHandle,
    QUERIES, get_engine, lock, lock_recover,
};
use crate::runs::close_runs;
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
        schema.inner.validate()?;

        match facts_sqlite_init::use_bundled() {
            Ok(()) | Err(facts_sqlite_init::UseBundledError::HostChosen) => {}
            Err(err) => return Err(err.into()),
        }

        let db = SqliteDatabase::open(&options)?;
        let core_engine = Engine::open(db, Arc::new(schema.inner.clone()))?;
        let migrate_flag = u32::from(core_engine.needs_migration());

        let handle = Arc::new(EngineHandle {
            schema: Arc::clone(core_engine.schema()),
            poisoned: AtomicBool::new(false),
            gate: Gate::new(),
            state: Mutex::new(EngineState {
                engine: Some(core_engine),
                partitions: Vec::new(),
                queries: Vec::new(),
                runs: Vec::new(),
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
/// Its partitions, queries and runs become invalid, and its open runs are cancelled. Using its
/// `FactsData` or its change sets then fails with `FACTS_ERROR_INVALID_HANDLE`, but the caller still
/// frees them. Its batches can still be filled.
///
/// Calls that are still running on other threads are a mistake of the host. They are stopped and fail
/// with `FACTS_ERROR_INVALID_HANDLE`, a stopped save is rolled back, and this waits for all of them. A
/// call that waits for a lock on the database stops only when it gets the lock or
/// `busy_timeout_ms` has passed.
///
/// A call can also be too far to be stopped, such as a save that is already committing. It then
/// succeeds. So only what the call itself returned tells whether it was done.
///
/// @param engine Engine handle to close.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_CALLS_RUNNING Calls were still running. The engine is closed anyway.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or already closed.
/// @retval FACTS_ERROR_DATABASE A run could not be cancelled, because of a SQLite error. Sets
/// `data.database`. The engine is closed anyway, as with the next two.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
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
            .ok_or_else(|| Failure::invalid_handle(CLOSED_ENGINE))?;
        // Every call on a partition or query passes this gate too.
        let stopped = handle
            .gate
            .close()
            .ok_or_else(|| Failure::invalid_handle(CLOSED_ENGINE))?;
        handle.gate.wait_until_idle();

        let (partitions, queries, ended_runs, core_engine) = {
            let mut state = lock_recover(&handle.state);
            (
                std::mem::take(&mut state.partitions),
                std::mem::take(&mut state.queries),
                close_runs(&handle, &mut state, None),
                // Closes the database even if something still refers to the handle.
                state.engine.take(),
            )
        };
        for query in queries {
            if let Some(query) = lock_recover(&QUERIES).remove(query.id) {
                drop(query.gate.close());
            }
        }
        for partition in partitions {
            if let Some(partition) = lock_recover(&PARTITIONS).remove(partition) {
                drop(partition.gate.close());
            }
        }
        let _ = lock_recover(&ENGINES).remove(engine.id);
        drop(core_engine);
        stopped.refuse("Calls were still running when their engine was closed")?;
        ended_runs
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
        handle.run("facts_migrate", |stopped| {
            handle.lock_state(stopped)?.engine_mut()?.migrate()?;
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
        handle.run("facts_kind_id", |stopped| {
            let state = handle.lock_state(stopped)?;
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
        handle.run("facts_property_id", |stopped| {
            let state = handle.lock_state(stopped)?;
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
        let id = lock(&CANCELS)?.insert(Arc::new(CancelHandle::new()))?;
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
        lock(&CANCELS)?
            .get(cancel.id)
            .ok_or_else(|| Failure::invalid_handle("Invalid or closed cancel handle"))?
            .cancel();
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

        let handle = get_engine(engine)?;
        handle.run("facts_partition_open", |stopped| {
            // Stays locked until the partition is in both lists.
            let mut state = handle.lock_state(stopped)?;
            let core_engine = state.engine_mut()?;
            // SAFETY: C callers pass readable `FactsText` entries valid for the call.
            let folder_roots =
                unsafe { read_folder_roots(core_engine.schema().input_folders(), folder_texts) }?;
            let partition_id = core_engine.open_partition(&key.inner, partition_mode)?;

            let id = lock(&PARTITIONS)?.insert(Arc::new(PartitionHandle {
                engine: Arc::clone(&handle),
                partition_id,
                folder_roots,
                gate: Gate::new(),
            }))?;
            state.partitions.push(id);
            partition_out.write(FactsPartition { id });
            Ok(())
        })
    })
}

/// Matches the paths of the host with the input folders of the schema. An empty path means that the
/// folder is not configured.
///
/// # Safety
/// `paths` must be valid for reading.
unsafe fn read_folder_roots(
    declared: &[String],
    paths: &[FactsText],
) -> Result<FolderRoots, Failure> {
    if paths.len() != declared.len() {
        return Err(Failure::invalid_argument(
            "`folder_count` does not match the schema's input folders",
        ));
    }
    let mut roots = Vec::with_capacity(declared.len());
    for (folder, path) in declared.iter().zip(paths) {
        let root = if path.length == 0 {
            None
        } else {
            // SAFETY: forwarded from caller.
            let path = unsafe {
                text_as_str(
                    *path,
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
        roots.push((folder.clone(), root));
    }
    Ok(FolderRoots(roots))
}

/// @brief Closes a partition handle, its queries and its runs, and cancels an open run. Calls that
/// still use them are stopped, as by `facts_close`.
/// @param partition Partition handle to close.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_CALLS_RUNNING Calls were still running. The partition is closed anyway.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid, closed, or its engine was closed.
/// @retval FACTS_ERROR_DATABASE A run could not be cancelled, because of a SQLite error. Sets
/// `data.database`. The partition is closed anyway, as with the next two.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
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
            .ok_or_else(|| Failure::invalid_handle(CLOSED_PARTITION))?;
        if handle.engine.gate.is_closed() {
            return Err(Failure::invalid_handle(CLOSED_PARTITION));
        }
        // Every call on a query of the partition passes this gate too.
        let stopped = handle
            .gate
            .close()
            .ok_or_else(|| Failure::invalid_handle(CLOSED_PARTITION))?;
        handle.gate.wait_until_idle();

        let (queries, ended_runs) = {
            let mut state = lock_recover(&handle.engine.state);
            state.partitions.retain(|&id| id != partition.id);
            let queries: Vec<_> = state
                .queries
                .extract_if(.., |query| query.partition == partition.id)
                .collect();
            (
                queries,
                close_runs(&handle.engine, &mut state, Some(partition.id)),
            )
        };
        for query in queries {
            if let Some(query) = lock_recover(&QUERIES).remove(query.id) {
                drop(query.gate.close());
            }
        }
        let _ = lock_recover(&PARTITIONS).remove(partition.id);
        stopped.refuse("Calls were still running when their partition was closed")?;
        ended_runs
    })
}

//! Engine lifecycle, schema id lookups, cancellation handles, and partitions.

use std::mem::MaybeUninit;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use facts_core::PartitionFolders;
use facts_core::{Engine, InputFolders, Need, PartitionMode};
use facts_core::{OutputFolders, PartitionId};
use facts_sqlite::{OpenMode, OpenOptions, SqliteDatabase};

use crate::batch::FactsBatch;
use crate::error::{FactsError, FactsErrorCode, FactsText, FactsTexts, Failure};
use crate::guard;
use crate::handles::{
    CANCELS, CLOSED_ENGINE, CLOSED_PARTITION, CancelHandle, CurrentCall, ENGINES, EngineHandle,
    EngineState, FactsCancel, FactsEngine, FactsPartition, Folders, Gate, PARTITIONS,
    PartitionHandle, QUERIES, get_engine, lock, lock_recover,
};
use crate::runs::close_runs;
use crate::schema::FactsSchema;
use crate::types::{
    FactsKindId, FactsOpenMode, FactsPartitionMode, FactsPropertyId, bytes_to_facts_text,
    read_enum, text_as_str,
};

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
    /// The folder of the files of jobs and change sets as UTF-8. Empty for the engine's own folder, which
    /// is next to the database and has its name with `.facts` added. The locks are always in that
    /// one. Must be empty for a database in memory, whose files are in a temporary folder.
    pub files_folder: FactsText,
    /// Whether to create a missing database file.
    pub mode: MaybeUninit<FactsOpenMode>,
    /// How many milliseconds to wait for locks, at most `INT32_MAX`. 0 does not wait.
    pub busy_timeout_ms: u32,
    /// For tests: shuffles the facts of every set lookup, the same way each time for the same seed. 0
    /// gives them in an arbitrary order.
    pub shuffle_seed: u64,
}

impl FactsOpenOptions {
    /// Returns `None` for the default folder.
    ///
    /// # Safety
    /// The text must be valid for reading for `'a`.
    unsafe fn read_files_folder<'a>(&self) -> Result<Option<&'a Path>, Failure> {
        // SAFETY: forwarded from caller.
        let folder = unsafe {
            text_as_str(
                self.files_folder,
                "`files_folder.data` is NULL",
                "`files_folder` is not valid UTF-8",
            )
        }?;
        if folder.contains('\0') {
            return Err(Failure::invalid_argument(
                "`files_folder` must not contain NUL bytes",
            ));
        }
        Ok((!folder.is_empty()).then(|| Path::new(folder)))
    }

    /// Checks the options and borrows their texts, except that of the files folder.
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

/// What the host must settle before it can use an engine.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsNeed {
    FactsNeedNothing = 0,
    /// The saved schema differs: `facts_migrate`.
    FactsNeedMigration = 1,
    /// The files are not in their folder: `facts_use_files_folder` or `facts_create_files_folder`.
    FactsNeedFilesFolder = 2,
}

/// @brief Opens or creates a FactsLib database and returns an engine handle. Call `facts_get_need`
/// next.
/// @param options The database and how to open it. Read during the call only.
/// @param schema Declared schema for this engine. Copied during the call.
/// @param[out] engine Receives the opened engine handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `options` has an invalid value.
/// @retval FACTS_ERROR_INVALID_VALUE `files_folder` is set for a database in memory.
/// @retval FACTS_ERROR_INVALID_DECLARATION The schema is invalid.
/// @retval FACTS_ERROR_ENGINE_FILE The files folder could not be read. `detail` holds the path.
/// @retval FACTS_ERROR_SQLITE_TOO_OLD The host's SQLite was refused.
/// @retval FACTS_ERROR_DATABASE Opening SQLite failed, or a kind takes too many steps to follow up to its
/// input facts. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored schema metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_open(
    options: Option<&FactsOpenOptions>,
    schema: Option<&FactsSchema>,
    engine: Option<&mut MaybeUninit<FactsEngine>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let options = options.ok_or_else(|| Failure::invalid_argument("`options` is NULL"))?;
        let schema = schema.ok_or_else(|| Failure::invalid_argument("`schema` is NULL"))?;
        let engine_out = engine.ok_or_else(|| Failure::invalid_argument("`engine` is NULL"))?;
        // SAFETY: C callers pass initialized options whose texts are valid for the call.
        let database_options = unsafe { options.read() }?;
        // SAFETY: as above.
        let files_folder = unsafe { options.read_files_folder() }?;
        // The engine checks this again, but only after the database file is created.
        schema.inner.validate()?;

        match facts_sqlite_init::use_bundled() {
            Ok(()) | Err(facts_sqlite_init::UseBundledError::HostChosen) => {}
            Err(err) => return Err(err.into()),
        }

        let mut db = SqliteDatabase::open(&database_options)?;
        let current_call = Arc::<CurrentCall>::default();
        db.stop_waiting_if({
            let current_call = Arc::clone(&current_call);
            move || current_call.is_stopped()
        })?;
        let mut core_engine = Engine::open(db, Arc::new(schema.inner.clone()), files_folder)?;
        if options.shuffle_seed != 0 {
            core_engine.shuffle_sets(options.shuffle_seed);
        }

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
            current_call,
            missing_folder: OnceLock::new(),
        });
        let id = lock(&ENGINES)?.insert(handle)?;
        engine_out.write(FactsEngine { id });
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
/// call that waits for a lock on the database stops waiting.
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
/// `data.database`. The engine is closed anyway, as with the next two, and the next run saves that one as
/// interrupted.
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

/// @brief Returns what the host must settle before it can use an engine. Ask again after settling it,
/// because there can be more. Until nothing is left, other calls on the engine fail.
/// @param engine Open engine handle.
/// @param[out] need Receives what to settle first.
/// @param[out] folder Receives where the files should have been for `FACTS_NEED_FILES_FOLDER`, and is
/// empty otherwise. It stays valid until the engine is closed.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_need(
    engine: FactsEngine,
    need: Option<&mut MaybeUninit<FactsNeed>>,
    folder: Option<&mut MaybeUninit<FactsText>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let need_out = need.ok_or_else(|| Failure::invalid_argument("`need` is NULL"))?;
        let folder_out = folder.ok_or_else(|| Failure::invalid_argument("`folder` is NULL"))?;
        let handle = get_engine(engine)?;
        handle.run("facts_get_need", |stopped| {
            let state = handle.lock_state(stopped)?;
            let core_engine = state.engine()?;
            let (need, folder) = match core_engine.need() {
                None => (FactsNeed::FactsNeedNothing, ""),
                Some(Need::Migration) => (FactsNeed::FactsNeedMigration, ""),
                Some(Need::FilesFolder) => {
                    let folder = core_engine
                        .files_folder()
                        .and_then(Path::to_str)
                        .ok_or_else(|| {
                            Failure::internal("the missing folder has no path".to_owned())
                        })?;
                    let folder = handle.missing_folder.get_or_init(|| folder.to_owned());
                    (FactsNeed::FactsNeedFilesFolder, folder.as_str())
                }
            };
            need_out.write(need);
            folder_out.write(bytes_to_facts_text(folder.as_bytes()));
            Ok(())
        })
    })
}

/// @brief Uses the files in `folder`, for an engine that needs its files folder. The path is not
/// saved, so give it to `facts_open` the next time.
/// @param engine Open engine handle.
/// @param folder The folder as UTF-8. It must have the files of this database.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL, or `folder` is empty or not valid.
/// @retval FACTS_ERROR_INVALID_VALUE `folder` has no files of a database, or those of another one.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_OUT_OF_ORDER The files folder is not missing.
/// @retval FACTS_ERROR_NEEDS_MIGRATION `facts_migrate` has not been called yet.
/// @retval FACTS_ERROR_ENGINE_FILE The folder could not be read. `detail` holds the path.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_use_files_folder(
    engine: FactsEngine,
    folder: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let folder = unsafe {
            text_as_str(
                folder,
                "`folder.data` is NULL",
                "`folder` is not valid UTF-8",
            )
        }?;
        if folder.is_empty() || folder.contains('\0') {
            return Err(Failure::invalid_argument(
                "`folder` must not be empty or contain NUL bytes",
            ));
        }
        let handle = get_engine(engine)?;
        handle.run("facts_use_files_folder", |stopped| {
            let mut state = handle.lock_state(stopped)?;
            state.engine_mut()?.use_files_folder(Path::new(folder))?;
            Ok(())
        })
    })
}

/// @brief Creates an empty files folder where the files should have been, for an engine that needs
/// its files folder. The facts whose files are lost stay as they are. If the old folder turns up again, it no
/// longer belongs to the database.
/// @param engine Open engine handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_INVALID_VALUE The folder has the files of another database.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_OUT_OF_ORDER The files folder is not missing.
/// @retval FACTS_ERROR_NEEDS_MIGRATION `facts_migrate` has not been called yet.
/// @retval FACTS_ERROR_NEEDS_FILES_FOLDER Someone else gave the database a new files folder just now.
/// `detail` holds the path of this one.
/// @retval FACTS_ERROR_ENGINE_FILE The folder could not be created. `detail` holds the path.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_create_files_folder(
    engine: FactsEngine,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let handle = get_engine(engine)?;
        handle.run("facts_create_files_folder", |stopped| {
            handle
                .lock_state(stopped)?
                .engine_mut()?
                .create_files_folder()?;
            Ok(())
        })
    })
}

/// @brief Deletes the files of jobs and change sets that no current fact has, in all partitions. Leaves
/// out those of change sets that are not freed yet. A file that cannot be deleted is left to the
/// next cleanup.
/// @param engine Open engine handle.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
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
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let handle = get_engine(engine)?;
        handle.run_cancellable("facts_delete_unused_files", cancel, |stopped| {
            let unused = handle
                .lock_state(stopped)?
                .engine_mut()?
                .find_unused_files()?;
            // Others can use the engine meanwhile.
            unused.delete(stopped)?;
            Ok(())
        })
    })
}

/// @brief Migrates the database to match the schema the engine was opened with.
/// @param engine Open engine handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_MIGRATION_REFUSED Saved schema differs from the requested schema.
/// @retval FACTS_ERROR_ENGINE_FILE The files folder could not be read. `detail` holds the path.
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

/// @brief Looks up a fact kind id by name.
/// @param engine Open engine handle.
/// @param name Fact kind name as UTF-8.
/// @param[out] kind Receives the kind id.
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
    kind: Option<&mut MaybeUninit<FactsKindId>>,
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
            kind_out.write(id.into());
            Ok(())
        })
    })
}

/// @brief Looks up a property id on a fact kind by name.
/// @param engine Open engine handle.
/// @param kind Fact kind id.
/// @param name Property name as UTF-8.
/// @param[out] property Receives the property id.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, UTF-8, kind, or property name.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_property_id(
    engine: FactsEngine,
    kind: FactsKindId,
    name: FactsText,
    property: Option<&mut MaybeUninit<FactsPropertyId>>,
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
                .property_id(kind.into(), name)
                .ok_or_else(|| Failure::invalid_argument("Unknown kind or property name"))?;
            prop_out.write(id.into());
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
/// @param input_folders Root paths of all input folders of the schema, in its order. Empty ones are not
/// configured.
/// @param output_folders Paths of all output folders of the schema, in its order. Empty ones are not
/// configured. They need not exist.
/// @param[out] partition Receives the opened partition handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, folder count, UTF-8, or unknown `mode`.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_INVALID_VALUE `key` is invalid, or an output folder is the same as another folder, or
/// one is in the other. The others are the input and output folders of all open partitions and the folder of
/// the engine's files. The same partition can be opened twice with the same folders.
/// @retval FACTS_ERROR_NEEDS_MIGRATION `facts_migrate` has not been called yet.
/// @retval FACTS_ERROR_NEEDS_FILES_FOLDER The files folder is missing. `detail` holds its path.
/// @retval FACTS_ERROR_PARTITION_NOT_FOUND Partition does not exist for `FACTS_PARTITION_OPEN`.
/// @retval FACTS_ERROR_PARTITION_EXISTS Partition already exists for `FACTS_PARTITION_CREATE`.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
///
/// # Safety
/// If a `count` is not 0, its `items` must point to that many readable `FactsText` values.
#[must_use]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_partition_open(
    engine: FactsEngine,
    key: Option<&FactsBatch>,
    mode: MaybeUninit<FactsPartitionMode>,
    input_folders: FactsTexts,
    output_folders: FactsTexts,
    partition: Option<&mut MaybeUninit<FactsPartition>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let key = key.ok_or_else(|| Failure::invalid_argument("`key` is NULL"))?;
        let partition_out =
            partition.ok_or_else(|| Failure::invalid_argument("`partition` is NULL"))?;
        // SAFETY: C callers pass a number.
        let mode = unsafe { read_enum(&mode) }?;
        // SAFETY: forwarded from caller.
        let input_folders = unsafe { input_folders.read("`input_folders.items` is NULL") }?;
        // SAFETY: forwarded from caller.
        let output_folders = unsafe { output_folders.read("`output_folders.items` is NULL") }?;

        let partition_mode = match mode {
            FactsPartitionMode::FactsPartitionOpen => PartitionMode::Open,
            FactsPartitionMode::FactsPartitionCreate => PartitionMode::Create,
            FactsPartitionMode::FactsPartitionOpenOrCreate => PartitionMode::OpenOrCreate,
        };

        let handle = get_engine(engine)?;
        handle.run("facts_partition_open", |stopped| {
            let schema = &handle.schema;
            let written = handle
                .lock_state(stopped)?
                .engine_mut()?
                .written_files_folder()?;
            // SAFETY: C callers pass readable `FactsText` entries valid for the call.
            let input = unsafe { read_folders(schema.input_folders().len(), input_folders) }?;
            // SAFETY: C callers pass readable `FactsText` entries valid for the call.
            let output = unsafe { read_folders(schema.output_folders().len(), output_folders) }?;
            let folders = Folders {
                input: InputFolders::new(schema, &input)?,
                output: OutputFolders::new(schema, &output)?,
                written,
            };
            // Without the lock, because a folder on another computer can take long.
            let places = PartitionFolders::find(&folders.input, &folders.output, &folders.written);

            // Stays locked until the partition is in both lists.
            let mut state = handle.lock_state(stopped)?;
            let existing = state.engine_mut()?.find_partition(&key.inner)?;
            require_apart(&places, existing, &state.partitions)?;
            let partition_id = state
                .engine_mut()?
                .open_partition(&key.inner, partition_mode)?;

            let id = lock(&PARTITIONS)?.insert(Arc::new(PartitionHandle {
                engine: Arc::clone(&handle),
                partition_id,
                folders,
                places,
                gate: Gate::new(),
            }))?;
            state.partitions.push(id);
            partition_out.write(FactsPartition { id });
            Ok(())
        })
    })
}

/// Reads the paths of `declared` folders. An empty path means that the folder is not configured.
///
/// # Safety
/// `paths` must be valid for reading.
unsafe fn read_folders(declared: usize, paths: &[FactsText]) -> Result<Vec<Option<&str>>, Failure> {
    if paths.len() != declared {
        return Err(Failure::invalid_argument(
            "The number of paths does not match the folders of the schema",
        ));
    }
    paths
        .iter()
        .map(|path| {
            // SAFETY: forwarded from caller.
            let path = unsafe {
                text_as_str(
                    *path,
                    "The path of a folder is NULL",
                    "The path of a folder is not valid UTF-8",
                )
            }?;
            if path.contains('\0') {
                return Err(Failure::invalid_argument(
                    "The path of a folder contains NUL bytes",
                ));
            }
            Ok((!path.is_empty()).then_some(path))
        })
        .collect()
}

/// Fails if an output folder overlaps another folder. `partition` is `None` if it is new, and `open` are
/// the open partitions.
fn require_apart(
    places: &PartitionFolders,
    partition: Option<PartitionId>,
    open: &[u64],
) -> Result<(), Failure> {
    let handles: Vec<_> = {
        let partitions = lock(&PARTITIONS)?;
        open.iter().filter_map(|&id| partitions.get(id)).collect()
    };
    let open: Vec<_> = handles
        .iter()
        .map(|handle| (handle.partition_id, &handle.places))
        .collect();
    Ok(places.check(partition, &open)?)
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
/// `data.database`. The partition is closed anyway, as with the next two, and the next run saves that one
/// as interrupted.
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

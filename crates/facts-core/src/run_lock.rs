//! Locks that show whether the process of an open run is still alive.

use std::collections::HashMap;
use std::fs::{File, OpenOptions, TryLockError, create_dir_all};
use std::io;
use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use crate::database::DatabaseError;
use crate::error::EngineError;
use crate::opening::locks_in;
use crate::runs::RunId;
use crate::schema::PartitionId;

/// How long to wait for a lock that is about to be released: one second in all.
const MAX_TRIES: u32 = 100;
const WAIT_BETWEEN_TRIES: Duration = Duration::from_millis(10);

/// The lock of a run. The operating system releases it when the process dies.
#[derive(Debug)]
pub(crate) enum RunLock {
    /// The file stays locked until it is closed.
    File {
        #[expect(dead_code, reason = "it only has to stay open")]
        file: File,
    },
    /// Only this engine can use the data, so only it can have a run in it.
    NotNeeded,
}

/// The runs that this engine has open, with their locks.
pub(crate) type OpenRuns = HashMap<RunId, RunLock>;

/// Locks a file that nobody else holds for long.
pub(crate) fn lock_file(file: &File, path: &Path) -> Result<(), EngineError> {
    for _ in 0..MAX_TRIES {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(TryLockError::WouldBlock) => sleep(WAIT_BETWEEN_TRIES),
            Err(TryLockError::Error(cause)) => {
                return Err(EngineError::EngineFile {
                    path: path.to_owned(),
                    cause,
                });
            }
        }
    }
    Err(DatabaseError::Busy.into())
}

/// Takes the lock of `partition` in a transaction that writes. Fails if the process of its `open` run
/// is still alive.
pub(crate) fn take_run_lock(
    engine_folder: Option<&Path>,
    partition: PartitionId,
    open: Option<RunId>,
    open_here: &OpenRuns,
) -> Result<RunLock, EngineError> {
    let Some(engine_folder) = engine_folder else {
        return match open {
            Some(run) if open_here.contains_key(&run) => Err(EngineError::RunAlreadyOpen(run)),
            Some(_) | None => Ok(RunLock::NotNeeded),
        };
    };
    // The file is never deleted: another process could then lock a new one at the same time.
    let folder = locks_in(engine_folder);
    let path = folder.join(partition.0.to_string());
    let failed = |cause: io::Error| EngineError::EngineFile {
        path: path.clone(),
        cause,
    };
    create_dir_all(&folder).map_err(failed)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(failed)?;
    let Some(open) = open else {
        // A run that has just ended is about to release the lock.
        lock_file(&file, &path)?;
        return Ok(RunLock::File { file });
    };
    match file.try_lock() {
        Ok(()) => Ok(RunLock::File { file }),
        Err(TryLockError::WouldBlock) => Err(EngineError::RunAlreadyOpen(open)),
        Err(TryLockError::Error(cause)) => Err(failed(cause)),
    }
}

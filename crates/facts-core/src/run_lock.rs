//! Locks that show whether the process of an open run is still alive.

use std::collections::HashMap;
use std::fs::{File, OpenOptions, TryLockError, create_dir_all};
use std::io;
use std::path::Path;

use crate::database::DatabaseError;
use crate::error::EngineError;
use crate::runs::RunId;
use crate::schema::PartitionId;

/// The lock of a run. The operating system releases it when the process dies.
#[derive(Debug)]
pub(crate) enum RunLock {
    /// The file stays locked until it is closed.
    File {
        #[expect(dead_code, reason = "it only has to stay open")]
        file: File,
    },
    /// The data dies with this process, so no other one can have a run in it.
    NotNeeded,
}

/// The runs that this engine has open, with their locks.
pub(crate) type OpenRuns = HashMap<RunId, RunLock>;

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
    let folder = engine_folder.join("locks");
    let path = folder.join(partition.0.to_string());
    let failed = |error: io::Error| EngineError::EngineFile {
        path: path.clone(),
        message: error.to_string(),
    };
    create_dir_all(&folder).map_err(failed)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(failed)?;
    match file.try_lock() {
        Ok(()) => Ok(RunLock::File { file }),
        Err(TryLockError::WouldBlock) => Err(match open {
            Some(run) => EngineError::RunAlreadyOpen(run),
            // Its run has just ended, and it is about to release the lock.
            None => DatabaseError::Busy.into(),
        }),
        Err(TryLockError::Error(error)) => Err(failed(error)),
    }
}

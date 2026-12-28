//! The files of change sets and jobs: who may write them, and which are deleted.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::batch::ValueError;
use crate::changes::ChangeSet;
use crate::chunk::Chunk;
use crate::database::{Database, DatabaseError};
use crate::engine::{Engine, in_transaction};
use crate::error::EngineError;
use crate::files::{FilesFolder, FoundFolder, Unused, WrittenFiles, find_change_sets};
use crate::opening::require_files_id;
use crate::run_lock::take_run_lock;
use crate::runs::AttemptId;
use crate::schema::is_same_schema;
use crate::value::{ChangeSetId, FileWriterId};

/// The files that no current fact had when they were found.
#[derive(Debug)]
pub struct UnusedFiles {
    /// `None` if there are no files at all.
    found: Option<(Arc<FilesFolder>, Unused)>,
}

impl UnusedFiles {
    /// Deletes them. Those that cannot be deleted are left to the next cleanup. This does not need the
    /// engine, which others can use meanwhile.
    pub fn delete(self, cancelled: &AtomicBool) -> Result<(), EngineError> {
        match self.found {
            Some((folder, unused)) => unused.delete(&folder, cancelled),
            None => Ok(()),
        }
    }
}

impl<D: Database> Engine<D> {
    /// Returns the files of a change set, which can be written without the engine. The first call gives
    /// them a folder of their own.
    pub fn change_set_files(
        &mut self,
        changes: &mut ChangeSet,
    ) -> Result<Arc<WrittenFiles>, EngineError> {
        self.require_ready()?;
        if !is_same_schema(changes.schema(), &self.schema) {
            return Err(ValueError::new("change set schema does not match engine schema").into());
        }
        if let Some(files) = &changes.files {
            return Ok(Arc::clone(files));
        }
        let folder = self.prepare_files_folder()?;
        let id = in_transaction(&mut self.database, |database| Ok(database.take_ids(1)?))?;
        let files = WrittenFiles::of_change_set(&folder, ChangeSetId(id))?;
        changes.files = Some(Arc::clone(&files));
        Ok(files)
    }

    /// Returns the files of a job that has no result yet. They can be written without the engine.
    pub fn job_files(
        &mut self,
        chunk: &mut Chunk,
        attempt: AttemptId,
    ) -> Result<Arc<WrittenFiles>, EngineError> {
        self.require_ready()?;
        chunk.unreported(attempt)?;
        if let Some(files) = chunk.files.get(&attempt) {
            return Ok(Arc::clone(files));
        }
        let folder = self.prepare_files_folder()?;
        let files = WrittenFiles::of_attempt(&folder, attempt);
        chunk.files.insert(attempt, Arc::clone(&files));
        Ok(files)
    }

    /// Finds the files that no current fact has, of all partitions. Leaves out those of open change
    /// sets. Fails if a run is open, because its jobs can still write files.
    pub fn find_unused_files(&mut self) -> Result<UnusedFiles, EngineError> {
        let folder = Arc::clone(self.require_ready()?);
        let has_files = folder.find()? == FoundFolder::Ours;
        // One that is closed after this is left out, and what one saved before is read below.
        let change_sets = find_change_sets(&folder)?;
        let engine_folder = self.database.engine_folder();
        let open_runs = &self.open_runs;
        // No run can start and no change set can be saved while this holds the lock for writing.
        let unused = in_transaction(&mut self.database, |database| {
            require_files_id(database, &folder)?;
            for (partition, run) in database.open_runs()? {
                // This fails unless the process of the run died.
                take_run_lock(engine_folder.as_deref(), partition, Some(run), open_runs)?;
            }
            let mut kept: HashMap<FileWriterId, HashSet<u32>> = HashMap::new();
            for (writer, index) in database.written_files()? {
                kept.entry(writer).or_default().insert(index);
            }
            Ok(Unused {
                change_sets,
                first_new: AttemptId(database.take_ids(0)?),
                kept,
            })
        })?;
        Ok(UnusedFiles {
            found: has_files.then_some((folder, unused)),
        })
    }
}

/// Whether the database is locked by someone else right now.
pub(crate) fn is_busy(error: &EngineError) -> bool {
    matches!(error, EngineError::Database(DatabaseError::Busy))
}

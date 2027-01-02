//! Deleting files that no fact has.

use std::collections::{HashMap, HashSet};
use std::fs::{self, DirEntry, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::engine::check_cancelled;
use crate::error::EngineError;
use crate::files::folder::{FilesFolder, FoundFolder, engine_file, ignore_failure};
use crate::files::names::{ATTEMPTS, CHANGE_SETS, parse_number, split_name};
use crate::run_lock::lock_file;
use crate::runs::AttemptId;
use crate::value::{ChangeSetId, FileWriterId};

/// What the names of the lock files of change sets start with.
const LOCK_PREFIX: &str = "manual-";

/// Shows that a change set is open. The operating system releases it when the process dies.
#[derive(Debug)]
pub(super) struct ChangeSetLock {
    path: PathBuf,
    file: File,
}

impl ChangeSetLock {
    /// Creates and takes the lock of a new change set.
    pub(super) fn take_new(locks: &Path, change_set: ChangeSetId) -> Result<Self, EngineError> {
        fs::create_dir_all(locks).map_err(engine_file(locks))?;
        let path = locks.join(format!("{LOCK_PREFIX}{}", change_set.0));
        loop {
            let file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)
                .map_err(engine_file(&path))?;
            lock_file(&file, &path)?;
            // A cleanup may have found the file before it was locked, and deleted it.
            if path.try_exists().map_err(engine_file(&path))? {
                return Ok(Self { path, file });
            }
        }
    }

    /// Takes the lock of a change set that may be open. Returns `None` if it is.
    fn try_take(path: PathBuf) -> Result<Option<Self>, EngineError> {
        let file = match OpenOptions::new().write(true).open(&path) {
            Ok(file) => file,
            // The change set was closed just now.
            Err(cause) if cause.kind() == ErrorKind::NotFound => return Ok(None),
            Err(cause) => return Err(engine_file(&path)(cause)),
        };
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { path, file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(cause)) => Err(engine_file(&path)(cause)),
        }
    }

    /// Deletes the file while it is still locked, so that nobody else takes it.
    pub(super) fn delete(self) {
        ignore_failure(fs::remove_file(&self.path));
        drop(self.file);
    }
}

/// The folders of closed change sets, and the locks that crashed ones left behind.
#[derive(Debug, Default)]
pub(crate) struct ClosedChangeSets {
    folders: Vec<ChangeSetId>,
    locks: Vec<ChangeSetLock>,
}

/// Finds the change sets that nobody has open. What one of them saved can be read afterwards.
///
/// `first_new` is the next one that will be created. If the database was restored from a backup, there can
/// already be folders from there on. They are left out, since a new change set could get one of them before
/// it is deleted.
pub(crate) fn find_change_sets(
    folder: &FilesFolder,
    first_new: ChangeSetId,
) -> Result<ClosedChangeSets, EngineError> {
    let mut found = ClosedChangeSets::default();
    let mut open = HashSet::new();
    let mut folders: Vec<ChangeSetId> = numbered_folders(&folder.root().join(CHANGE_SETS))?
        .into_iter()
        .map(|(id, _)| ChangeSetId(id))
        .filter(|id| *id < first_new)
        .collect();
    // An open change set has its lock before its folder, and until its folder is cleaned up.
    for entry in entries(folder.locks())? {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix(LOCK_PREFIX))
            .and_then(parse_number)
            .map(ChangeSetId)
            .filter(|id| *id < first_new)
        else {
            continue;
        };
        match ChangeSetLock::try_take(entry.path())? {
            Some(lock) => found.locks.push(lock),
            None => {
                open.insert(id);
            }
        }
    }
    folders.retain(|id| !open.contains(id));
    found.folders = folders;
    Ok(found)
}

/// What a cleanup did. It counts files and not their folders.
#[derive(Debug, Default)]
pub struct DeletedFiles {
    pub deleted_count: u32,
    pub deleted_bytes: u64,
    /// What could not be deleted. The next cleanup tries it again.
    pub not_deleted: Vec<NotDeletedFile>,
}

/// An unused file that is still there, or a folder that could not be read and may have some.
#[derive(Debug)]
pub struct NotDeletedFile {
    pub path: PathBuf,
    pub cause: io::Error,
}

/// What a cleanup deletes.
#[derive(Debug)]
pub(crate) struct Unused {
    pub(crate) change_sets: ClosedChangeSets,
    /// Attempts from this one on started after `kept` was read.
    pub(crate) first_new: AttemptId,
    /// The files that facts have.
    pub(crate) kept: HashMap<FileWriterId, HashSet<u32>>,
}

impl Unused {
    /// Deletes what it can.
    pub(crate) fn delete(
        self,
        folder: &FilesFolder,
        cancelled: &AtomicBool,
    ) -> Result<DeletedFiles, EngineError> {
        for lock in self.change_sets.locks {
            lock.delete();
        }
        let mut deleted = DeletedFiles::default();
        let none = HashSet::new();
        let kept_of = |writer| self.kept.get(&writer).unwrap_or(&none);
        for (id, path) in numbered_folders(&folder.root().join(ATTEMPTS))? {
            check_cancelled(cancelled)?;
            let attempt = AttemptId(id);
            if attempt < self.first_new {
                delete_unkept(&path, kept_of(FileWriterId::Attempt(attempt)), &mut deleted);
            }
        }
        for id in self.change_sets.folders {
            check_cancelled(cancelled)?;
            let writer = FileWriterId::ChangeSet(id);
            delete_unkept(&folder.folder_of(writer), kept_of(writer), &mut deleted);
        }
        Ok(deleted)
    }
}

/// Deletes the folders of these attempts, unless the files belong to another database.
pub(crate) fn delete_attempts(folder: &FilesFolder, attempts: &[AttemptId]) {
    if attempts.is_empty() || !matches!(folder.find(), Ok(FoundFolder::Ours)) {
        return;
    }
    for attempt in attempts {
        ignore_failure(fs::remove_dir_all(
            folder.folder_of(FileWriterId::Attempt(*attempt)),
        ));
    }
}

/// Deletes the files in the folder of a job or change set whose indexes are not in `kept`, and the
/// folders that are empty then. Leaves what it cannot delete. If nothing is kept, files with other names
/// are deleted too.
pub(super) fn delete_unkept(folder: &Path, kept: &HashSet<u32>, deleted: &mut DeletedFiles) {
    let entries = match read_own_entries(folder) {
        Ok(entries) => entries,
        Err(cause) => return deleted.leave(folder, cause),
    };
    for entry in entries {
        let path = entry.path();
        if entry.file_type().is_ok_and(|it| it.is_dir()) {
            delete_unkept(&path, kept, deleted);
            continue;
        }
        let name = entry.file_name();
        let index = name.to_str().and_then(split_name).map(|(index, _)| index);
        if kept.is_empty() || index.is_some_and(|index| !kept.contains(&index)) {
            match delete_file(&entry) {
                Ok(bytes) => {
                    deleted.deleted_count = deleted.deleted_count.saturating_add(1);
                    deleted.deleted_bytes = deleted.deleted_bytes.saturating_add(bytes);
                }
                Err(cause) => deleted.leave(&path, cause),
            }
        }
    }
    // This fails if something is left in it.
    ignore_failure(fs::remove_dir(folder));
}

/// Returns how large the file was.
fn delete_file(entry: &DirEntry) -> io::Result<u64> {
    let size = entry.metadata()?.len();
    fs::remove_file(entry.path())?;
    Ok(size)
}

impl DeletedFiles {
    fn leave(&mut self, path: &Path, cause: io::Error) {
        // Another cleanup deleted it just now.
        if cause.kind() == ErrorKind::NotFound {
            return;
        }
        self.not_deleted.push(NotDeletedFile {
            path: path.to_owned(),
            cause,
        });
    }
}

/// Returns the folders in `parent` whose names are numbers.
fn numbered_folders(parent: &Path) -> Result<Vec<(i64, PathBuf)>, EngineError> {
    Ok(entries(parent)?
        .into_iter()
        .filter(|entry| entry.file_type().is_ok_and(|it| it.is_dir()))
        .filter_map(|entry| Some((parse_number(entry.file_name().to_str()?)?, entry.path())))
        .collect())
}

/// Returns what is in `folder`, or nothing if it does not exist.
fn entries(folder: &Path) -> Result<Vec<DirEntry>, EngineError> {
    match read_entries(folder) {
        Err(cause) if cause.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        result => result.map_err(engine_file(folder)),
    }
}

/// Returns what is in `folder`, unless a link took its place since it was found. That may lead outside the
/// files folder.
fn read_own_entries(folder: &Path) -> io::Result<Vec<DirEntry>> {
    if !fs::symlink_metadata(folder)?.is_dir() {
        return Err(ErrorKind::NotADirectory.into());
    }
    read_entries(folder)
}

fn read_entries(folder: &Path) -> io::Result<Vec<DirEntry>> {
    fs::read_dir(folder)?.collect()
}

#[cfg(all(test, unix))]
mod tests {
    use std::error::Error;
    use std::os::unix::fs::symlink;

    use facts_test_support::temp_root;

    use super::*;

    #[test]
    fn a_link_in_place_of_a_folder_is_not_followed() -> Result<(), Box<dyn Error>> {
        let root = temp_root().join(format!("factslib_cleanup_{}", std::process::id()));
        let outside = root.join("outside");
        let link = root.join("1");
        fs::create_dir_all(&outside)?;
        fs::write(outside.join("thesis.pdf"), "")?;
        symlink(&outside, &link)?;

        let mut deleted = DeletedFiles::default();
        delete_unkept(&link, &HashSet::new(), &mut deleted);

        assert!(outside.join("thesis.pdf").exists());
        assert_eq!(deleted.deleted_count, 0);
        let left: Vec<_> = deleted.not_deleted.iter().map(|left| &left.path).collect();
        assert_eq!(left, [&link]);
        fs::remove_dir_all(root)?;
        Ok(())
    }
}

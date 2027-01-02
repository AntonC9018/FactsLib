//! Writing the files of jobs and change sets.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, ErrorKind, IntoInnerError, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::batch::{FactBatch, ValueError};
use crate::error::EngineError;
use crate::files::cleanup::{ChangeSetLock, DeletedFiles, delete_unkept};
use crate::files::folder::{FilesFolder, engine_file, ignore_failure};
use crate::files::input::{hash_all, size_and_time};
use crate::files::names::check_new_name;
use crate::relative_path::{RelativePathBuf, without_case};
use crate::runs::AttemptId;
use crate::schema::properties_with_ids;
use crate::validation::{fact_kind_of, rows_of, value_of};
use crate::value::{ChangeSetId, FileMeta, FileOrigin, FileWriterId, Hash, Hasher, Value};

const BUFFER_SIZE: usize = 65_536;

/// The files that one job or change set writes, in a folder of its own. Many threads can write at once.
///
/// Dropping those of a change set deletes the files that no saved entry has. Those of a job stay until
/// a cleanup, so that the files of a failed one can be looked at.
#[derive(Debug)]
pub struct WrittenFiles {
    files_folder: Arc<FilesFolder>,
    by: FileWriterId,
    folder: PathBuf,
    /// Keeps a cleanup out of the folder. `None` for a job, whose run has a lock.
    lock: Option<ChangeSetLock>,
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    next_index: u32,
    /// The names that a job has used, in lower case.
    used_names: HashSet<String>,
    completed: HashMap<u32, Arc<CompletedFile>>,
    /// The folders whose names are on disk for sure.
    synced_folders: HashSet<PathBuf>,
    /// The files that saved entries have.
    kept: HashSet<u32>,
}

/// A file that was written and is on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedFile {
    pub by: FileWriterId,
    pub index: u32,
    /// The name that it was created with.
    pub path: RelativePathBuf,
    pub full_path: PathBuf,
    pub meta: FileMeta,
}

impl CompletedFile {
    /// The value for a file property.
    #[must_use]
    pub fn value(&self) -> Value<'_> {
        Value::File {
            origin: FileOrigin::Written {
                by: self.by,
                index: self.index,
            },
            path: self.path.as_path(),
            meta: self.meta,
        }
    }
}

impl WrittenFiles {
    pub(crate) fn of_attempt(
        files_folder: &Arc<FilesFolder>,
        attempt: AttemptId,
    ) -> Result<Arc<Self>, EngineError> {
        // Otherwise this could delete files of another database.
        files_folder.require_ours()?;
        Ok(Arc::new(Self::new(
            files_folder,
            FileWriterId::Attempt(attempt),
            None,
        )))
    }

    /// Locks the folder of a change set before it exists.
    pub(crate) fn of_change_set(
        files_folder: &Arc<FilesFolder>,
        change_set: ChangeSetId,
    ) -> Result<Arc<Self>, EngineError> {
        let lock = ChangeSetLock::take_new(files_folder.locks(), change_set)?;
        Ok(Arc::new(Self::new(
            files_folder,
            FileWriterId::ChangeSet(change_set),
            Some(lock),
        )))
    }

    fn new(files_folder: &Arc<FilesFolder>, by: FileWriterId, lock: Option<ChangeSetLock>) -> Self {
        let folder = files_folder.folder_of(by);
        // A database that was restored from a backup gives out ids again that already have files.
        ignore_failure(fs::remove_dir_all(&folder));
        Self {
            folder,
            files_folder: Arc::clone(files_folder),
            by,
            lock,
            state: Mutex::default(),
        }
    }

    /// Creates a file with this name, which can be inside folders. A job can use a name only once.
    pub fn create(self: &Arc<Self>, name: &str) -> Result<FileWriter, EngineError> {
        let new_file = NewFile::reserve(self, name)?;
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&new_file.full_path)
            .map_err(engine_file(&new_file.full_path))?;
        Ok(FileWriter {
            file: Some(BufWriter::with_capacity(BUFFER_SIZE, file)),
            hasher: Hasher::new(),
            size: 0,
            new_file,
        })
    }

    /// Copies a file whose hash is known. The file system shares the content if it can. Only Linux can stop
    /// before the whole file is copied.
    pub fn copy(
        self: &Arc<Self>,
        source: &Path,
        source_hash: Hash,
        name: &str,
        cancelled: &AtomicBool,
    ) -> Result<Arc<CompletedFile>, EngineError> {
        let new_file = NewFile::reserve(self, name)?;
        let mut copy = copy_content(source, &new_file.full_path, cancelled)?;
        let (hash, _) = hash_all(&mut copy, cancelled, engine_file(&new_file.full_path))?;
        if hash != source_hash {
            drop(copy);
            return Err(EngineError::EngineFile {
                path: source.to_owned(),
                cause: io::Error::new(
                    ErrorKind::InvalidData,
                    "it has changed since it was recorded",
                ),
            });
        }
        new_file.complete(&copy, hash)
    }

    /// Returns the completed file with this index.
    fn find(&self, index: u32) -> Option<Arc<CompletedFile>> {
        self.state().completed.get(&index).cloned()
    }

    /// Marks files that saved entries have.
    pub(crate) fn keep(&self, indexes: impl IntoIterator<Item = u32>) {
        self.state().kept.extend(indexes);
    }

    pub(crate) fn files_folder(&self) -> &FilesFolder {
        &self.files_folder
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Every change of it is complete at once, so a panic elsewhere does not harm it.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for WrittenFiles {
    fn drop(&mut self) {
        if let FileWriterId::Attempt(_) = self.by {
            return;
        }
        delete_unkept(
            &self.folder,
            &self.state().kept,
            &mut DeletedFiles::default(),
        );
        if let Some(lock) = self.lock.take() {
            lock.delete();
        }
    }
}

/// Copies the content of `source` to a new file at `target`, and returns it opened at its start.
#[cfg(target_os = "linux")]
pub(super) fn copy_content(
    source: &Path,
    target: &Path,
    cancelled: &AtomicBool,
) -> Result<File, EngineError> {
    use std::io::{Read as _, Seek as _};

    /// How much to copy between two looks at `cancelled`.
    const PART: u64 = 64 * 1024 * 1024;

    let mut source = File::open(source).map_err(engine_file(source))?;
    let failed = engine_file(target);
    let mut copy = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(&failed)?;
    loop {
        crate::engine::check_cancelled(cancelled)?;
        // Between two files, this shares the content where the file system can.
        let part = &mut io::Read::by_ref(&mut source).take(PART);
        let copied = io::copy(part, &mut copy).map_err(&failed)?;
        if copied == 0 {
            break;
        }
    }
    copy.rewind().map_err(&failed)?;
    Ok(copy)
}

/// Copies `source` to a new file at `target`, and returns it opened at its start.
#[cfg(not(target_os = "linux"))]
pub(super) fn copy_content(
    source: &Path,
    target: &Path,
    cancelled: &AtomicBool,
) -> Result<File, EngineError> {
    crate::engine::check_cancelled(cancelled)?;
    let failed = engine_file(target);
    // Otherwise the error below could be about either file.
    drop(File::open(source).map_err(engine_file(source))?);
    // This shares the content where the file system can, but replaces what is there. It cannot be stopped.
    if target.try_exists().map_err(&failed)? {
        return Err(failed(ErrorKind::AlreadyExists.into()));
    }
    fs::copy(source, target).map_err(&failed)?;
    #[cfg(windows)]
    {
        // The copy is read-only if the source is. It could then not be forced to disk or deleted.
        let mut permissions = fs::metadata(target).map_err(&failed)?.permissions();
        permissions.set_readonly(false);
        fs::set_permissions(target, permissions).map_err(&failed)?;
    }
    OpenOptions::new()
        .read(true)
        .write(cfg!(windows))
        .open(target)
        .map_err(&failed)
}

/// A file that is not complete yet. Dropping it deletes the file and frees its name.
#[derive(Debug)]
struct NewFile {
    files: Arc<WrittenFiles>,
    index: u32,
    path: RelativePathBuf,
    full_path: PathBuf,
    is_complete: bool,
}

impl NewFile {
    /// Takes the next index, and creates the folders of the file.
    fn reserve(files: &Arc<WrittenFiles>, name: &str) -> Result<Self, EngineError> {
        let path = check_new_name(name)?;
        files.files_folder.require_ours()?;
        let index = {
            let mut state = files.state();
            let index = state.next_index;
            let next_index = index
                .checked_add(1)
                .ok_or_else(|| ValueError::new("too many files were created"))?;
            if matches!(files.by, FileWriterId::Attempt(_))
                && !state.used_names.insert(without_case(name))
            {
                return Err(ValueError::new(format!(
                    "the job has already created a file named '{name}' (ignoring case)"
                ))
                .into());
            }
            state.next_index = next_index;
            index
        };
        // From here on, dropping it frees the name.
        let new_file = Self {
            files: Arc::clone(files),
            index,
            path: path.to_buf(),
            full_path: files.files_folder.path_of(files.by, index, path),
            is_complete: false,
        };
        let parent = new_file.full_path.parent().unwrap_or(&files.folder);
        fs::create_dir_all(parent).map_err(engine_file(parent))?;
        Ok(new_file)
    }

    /// Forces the name of the file, and those of the new folders that it is in, to disk.
    fn sync_names(&self) -> Result<(), EngineError> {
        let files_folder = &self.files.files_folder;
        let mut synced = Vec::new();
        for path in self.full_path.ancestors() {
            if path == files_folder.root() || self.files.state().synced_folders.contains(path) {
                break;
            }
            if let Some(parent) = path.parent() {
                files_folder.sync_folder(parent)?;
            }
            if path != self.full_path {
                synced.push(path.to_owned());
            }
        }
        self.files.state().synced_folders.extend(synced);
        Ok(())
    }

    /// Forces `file`, which is this one, and its name to disk.
    fn complete(mut self, file: &File, hash: Hash) -> Result<Arc<CompletedFile>, EngineError> {
        let failed = engine_file(&self.full_path);
        if !self.files.files_folder.is_temporary() {
            file.sync_all().map_err(&failed)?;
            self.sync_names()?;
        }
        let (size, modified_at) = file
            .metadata()
            .and_then(|metadata| size_and_time(&metadata))
            .map_err(&failed)?
            .ok_or_else(|| failed(io::Error::other("its size or time is too large")))?;
        let completed = Arc::new(CompletedFile {
            by: self.files.by,
            index: self.index,
            path: self.path.clone(),
            full_path: self.full_path.clone(),
            meta: FileMeta {
                size,
                modified_at,
                hash,
                hash_again: false,
            },
        });
        self.files
            .state()
            .completed
            .insert(self.index, Arc::clone(&completed));
        self.is_complete = true;
        Ok(completed)
    }
}

impl Drop for NewFile {
    fn drop(&mut self) {
        if self.is_complete {
            return;
        }
        ignore_failure(fs::remove_file(&self.full_path));
        self.files
            .state()
            .used_names
            .remove(&without_case(self.path.as_str()));
    }
}

/// Writes one new file. Dropping it before [`Self::complete`] deletes the file.
#[derive(Debug)]
pub struct FileWriter {
    // It is closed before `new_file` is dropped, because Windows deletes a file only when it is closed.
    /// `None` after a write failed.
    file: Option<BufWriter<File>>,
    hasher: Hasher,
    size: u64,
    new_file: NewFile,
}

impl FileWriter {
    /// Adds bytes at the end. If this fails, the file cannot be completed any more.
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), EngineError> {
        let file = self.file.as_mut().ok_or_else(broken)?;
        if let Err(cause) = file.write_all(bytes) {
            self.file = None;
            return Err(engine_file(&self.new_file.full_path)(cause));
        }
        self.hasher.update(bytes);
        self.size = self
            .size
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        Ok(())
    }

    /// Forces the file to disk. Afterwards it can be in facts of the job or change set that created it.
    pub fn complete(self) -> Result<Arc<CompletedFile>, EngineError> {
        let file = self.file.ok_or_else(broken)?.into_inner();
        let checked = file.map_err(IntoInnerError::into_error).and_then(|file| {
            match file.metadata()?.len() {
                size if size == self.size => Ok(file),
                _ => Err(io::Error::other("something else has written to it")),
            }
        });
        let file = checked.map_err(engine_file(&self.new_file.full_path))?;
        self.new_file.complete(&file, self.hasher.finish())
    }
}

fn broken() -> EngineError {
    EngineError::out_of_order("the file cannot be written any more, because writing to it failed")
}

/// Checks that every file in `facts` was written by the job or change set that they are for, whose
/// files are `files`.
pub(crate) fn check_written_files(
    facts: &FactBatch,
    files: Option<&WrittenFiles>,
) -> Result<(), ValueError> {
    for row in rows_of(facts) {
        let (_, kind) = fact_kind_of(row)?;
        for (id, property) in properties_with_ids(&kind.properties) {
            let value = value_of(row, id)?;
            let Value::File { origin, path, .. } = value else {
                continue;
            };
            let is_known = match origin {
                FileOrigin::Written { by, index } => files
                    .filter(|files| files.by == by)
                    .and_then(|files| files.find(index))
                    .is_some_and(|file| file.value() == value),
                FileOrigin::InputFolder(_) => false,
            };
            if !is_known {
                return Err(ValueError::new(format!(
                    "property '{}' of kind '{}' has the file '{path}', which was not created for \
                     this fact: copy it",
                    property.name, kind.name
                )));
            }
        }
    }
    Ok(())
}

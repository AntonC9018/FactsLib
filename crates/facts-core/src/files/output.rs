//! The folders of the user that files are published to. What to do with each file is decided elsewhere.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::thread::sleep;
use std::time::Duration;

use crate::batch::ValueError;
use crate::engine::check_cancelled;
use crate::error::EngineError;
use crate::files::folder::{FilesFolder, engine_file, ignore_failure};
use crate::files::input::{FileHashing, InputFile, InputFolders, size_and_time};
use crate::files::writer::copy_content;
use crate::relative_path::{RelativePath, without_case};
use crate::schema::{OutputFolderId, PartitionId, Schema};
use crate::value::{FileMeta, FileWriterId, Hash, Hasher, Timestamp};

/// The declared output folders of a partition, with their paths on disk if the host gave them.
#[derive(Debug, Clone, Default)]
pub struct OutputFolders(Vec<(String, Option<PathBuf>)>);

impl OutputFolders {
    /// `paths` has one for each folder of `schema`, in its order.
    pub fn new(schema: &Schema, paths: &[Option<&str>]) -> Result<Self, EngineError> {
        let declared = schema.output_folders();
        if paths.len() != declared.len() {
            return Err(ValueError::new(format!(
                "{} paths of output folders were given, but {} folders are declared",
                paths.len(),
                declared.len()
            ))
            .into());
        }
        let folders = declared
            .iter()
            .zip(paths)
            .map(|(folder, path)| {
                // It stays right when the current folder of the process changes.
                let path = path
                    .map(|path| std::path::absolute(path).map_err(engine_file(Path::new(path))));
                Ok((folder.name.clone(), path.transpose()?))
            })
            .collect::<Result<_, EngineError>>()?;
        Ok(Self(folders))
    }

    /// Fails if the folder is not declared, or if the host did not give its path.
    pub fn path_of(&self, folder: OutputFolderId) -> Result<&Path, ValueError> {
        let (name, path) = self
            .0
            .get(folder.index())
            .ok_or_else(|| ValueError::new(format!("unknown output folder id: {}", folder.0)))?;
        path.as_deref().ok_or_else(|| {
            ValueError::new(format!(
                "the partition was opened without a path for output folder '{name}'"
            ))
        })
    }

    /// The folders whose paths are known.
    pub(crate) fn known(&self) -> impl Iterator<Item = (&str, &Path)> {
        self.0
            .iter()
            .filter_map(|(name, path)| Some((name.as_str(), path.as_deref()?)))
    }
}

/// Where a folder really is, to find out whether two of them overlap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FolderPlace(PathBuf);

impl FolderPlace {
    /// Follows the links in `path`. The folder need not exist.
    pub(crate) fn of(path: &Path) -> Self {
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        for existing in absolute.ancestors() {
            if let (Ok(place), Ok(rest)) =
                (fs::canonicalize(existing), absolute.strip_prefix(existing))
            {
                return Self(rest.components().fold(place, |mut place, part| {
                    // Nothing after `existing` is there, so it is no link.
                    if part == Component::ParentDir {
                        place.pop();
                    } else {
                        place.push(part);
                    }
                    place
                }));
            }
        }
        Self(absolute)
    }

    /// Whether they are the same folder, or one is in the other.
    fn overlaps(&self, other: &Self) -> bool {
        let parts = |place: &Self| -> Vec<String> {
            place
                .0
                .components()
                .map(|part| as_on_disk(&part.as_os_str().to_string_lossy()))
                .collect()
        };
        let (left, right) = (parts(self), parts(other));
        left.iter().zip(&right).all(|(left, right)| left == right)
    }
}

/// Where the folders really are that a partition is opened with.
#[derive(Debug)]
pub struct PartitionFolders {
    engine: FolderInUse,
    input: Vec<FolderInUse>,
    output: Vec<FolderInUse>,
}

/// A folder that is in use.
#[derive(Debug)]
struct FolderInUse {
    /// Such as `input folder 'scans'`.
    what: String,
    path: PathBuf,
    place: FolderPlace,
}

impl PartitionFolders {
    /// Looks at the disk to follow links, which can take long if a folder is on another computer.
    #[must_use]
    pub fn find(input: &InputFolders, output: &OutputFolders, files_folder: &FilesFolder) -> Self {
        let engine = "the folder of the engine's files".to_owned();
        let mut found = Self {
            engine: FolderInUse::find(engine, files_folder.root()),
            input: Vec::new(),
            output: Vec::new(),
        };
        // Nothing can overlap an output folder if none is declared.
        if !output.0.is_empty() {
            let find = |(kind, (name, path)): (&str, (&str, &Path))| {
                FolderInUse::find(format!("{kind} '{name}'"), path)
            };
            found.input = input
                .known()
                .map(|folder| find(("input folder", folder)))
                .collect();
            found.output = output
                .known()
                .map(|folder| find(("output folder", folder)))
                .collect();
        }
        found
    }

    /// Fails if files that are published could end up among those that the engine reads or publishes for
    /// another reason. So an output folder must be apart from every other folder, but the same partition
    /// can be open twice. `partition` is `None` if it is new, and `open` are those that are open already.
    pub fn check(
        &self,
        partition: Option<PartitionId>,
        open: &[(PartitionId, &Self)],
    ) -> Result<(), ValueError> {
        for (index, output) in self.output.iter().enumerate() {
            let others = [&self.engine]
                .into_iter()
                .chain(&self.input)
                .chain(self.output.iter().skip(index.saturating_add(1)));
            for other in others {
                output.require_apart(other)?;
            }
        }
        for &(id, open) in open {
            for output in &self.output {
                let is_same = |other: &&FolderInUse| {
                    Some(id) == partition
                        && output.what == other.what
                        && output.place == other.place
                };
                let others = open.output.iter().filter(|other| !is_same(other));
                for other in open.input.iter().chain(others) {
                    output.require_apart(other)?;
                }
            }
            for output in &open.output {
                for input in &self.input {
                    output.require_apart(input)?;
                }
            }
        }
        Ok(())
    }
}

impl FolderInUse {
    fn find(what: String, path: &Path) -> Self {
        Self {
            what,
            path: path.to_owned(),
            place: FolderPlace::of(path),
        }
    }

    fn require_apart(&self, other: &Self) -> Result<(), ValueError> {
        if !self.place.overlaps(&other.place) {
            return Ok(());
        }
        Err(ValueError::new(format!(
            "{} at '{}' overlaps {} at '{}'",
            self.what,
            self.path.display(),
            other.what,
            other.path.display()
        )))
    }
}

/// Returns the same for names that are the same file on this system. A single folder can differ from
/// what is usual on its system, but nothing says so in advance.
pub(crate) fn as_on_disk(name: &str) -> String {
    if cfg!(any(windows, target_os = "macos")) {
        without_case(name)
    } else {
        name.to_owned()
    }
}

/// Lets only one publish at a time change an output folder. The operating system releases it when the
/// process dies.
#[derive(Debug)]
pub struct PublishLock {
    #[expect(dead_code, reason = "it only has to stay open")]
    file: File,
}

impl PublishLock {
    /// Waits for another publish to `folder` to end.
    pub fn take(
        files_folder: &FilesFolder,
        folder: &Path,
        cancelled: &AtomicBool,
    ) -> Result<Self, EngineError> {
        const WAIT_BETWEEN_TRIES: Duration = Duration::from_millis(10);

        files_folder.create_locks()?;
        let mut hasher = Hasher::new();
        hasher.update(as_on_disk(&FolderPlace::of(folder).0.to_string_lossy()).as_bytes());
        // The file is never deleted: another process could then lock a new one at the same time.
        let path = files_folder
            .locks()
            .join(format!("output-{}", hasher.finish()));
        let failed = engine_file(&path);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(&failed)?;
        loop {
            check_cancelled(cancelled)?;
            match file.try_lock() {
                Ok(()) => return Ok(Self { file }),
                Err(TryLockError::WouldBlock) => sleep(WAIT_BETWEEN_TRIES),
                Err(TryLockError::Error(cause)) => return Err(failed(cause)),
            }
        }
    }
}

/// Why a file could not be published or deleted.
#[derive(Debug)]
pub struct PublishError {
    pub message: String,
    /// What the operating system said, if it was asked.
    pub cause: Option<io::Error>,
}

impl PublishError {
    fn new(message: String) -> Self {
        Self {
            message,
            cause: None,
        }
    }

    fn of_file(path: &Path, cause: io::Error) -> Self {
        Self {
            message: format!("cannot use '{}': {cause}", path.display()),
            cause: Some(cause),
        }
    }
}

/// A problem with one file, or one that ends the whole publish.
#[derive(Debug)]
pub(crate) enum Stop {
    File(PublishError),
    All(EngineError),
}

impl From<PublishError> for Stop {
    fn from(error: PublishError) -> Self {
        Self::File(error)
    }
}

impl From<EngineError> for Stop {
    fn from(error: EngineError) -> Self {
        match error {
            EngineError::EngineFile { path, cause }
            | EngineError::InputFile {
                path,
                cause: Some(cause),
            } => Self::File(PublishError::of_file(&path, cause)),
            EngineError::InputFile { path, cause: None } => Self::File(PublishError::new(format!(
                "'{}' changed while it was read",
                path.display()
            ))),
            error @ (EngineError::Declaration(_)
            | EngineError::Value(_)
            | EngineError::OutOfOrder(_)
            | EngineError::NeedsMigration
            | EngineError::NeedsFilesFolder { .. }
            | EngineError::MigrationRefused(_)
            | EngineError::PartitionNotFound
            | EngineError::PartitionExists
            | EngineError::RunAlreadyOpen(_)
            | EngineError::JobNotFound(_)
            | EngineError::Cancelled
            | EngineError::Database(_)
            | EngineError::RollBackFailed { .. }
            | EngineError::Internal(_)) => Self::All(error),
        }
    }
}

/// Turns a problem with one file into a value, so that the others go on.
pub(crate) fn per_file<T>(result: Result<T, Stop>) -> Result<Result<T, PublishError>, EngineError> {
    match result {
        Ok(value) => Ok(Ok(value)),
        Err(Stop::File(error)) => Ok(Err(error)),
        Err(Stop::All(error)) => Err(error),
    }
}

/// What was at a path. If it is something else later, somebody else changed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seen {
    Nothing,
    File {
        size: i64,
        modified_at: Timestamp,
    },
    /// A link, or something else that is neither a file nor a folder.
    Other,
    Folder,
}

impl Seen {
    fn at(path: &Path) -> Result<Self, PublishError> {
        let failed = |cause| PublishError::of_file(path, cause);
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(cause) if cause.kind() == ErrorKind::NotFound => return Ok(Self::Nothing),
            Err(cause) => return Err(failed(cause)),
        };
        if metadata.is_dir() {
            return Ok(Self::Folder);
        }
        if !metadata.is_file() {
            return Ok(Self::Other);
        }
        Ok(match size_and_time(&metadata).map_err(failed)? {
            Some((size, modified_at)) => Self::File { size, modified_at },
            // Its time is too far away to be recorded, so it is not one of ours.
            None => Self::Other,
        })
    }

    /// Whether it is a file with the time that was recorded, as far as the file system can save it.
    pub(crate) fn has_time_of(self, recorded: &FileMeta) -> bool {
        matches!(self, Self::File { modified_at, .. } if is_time_of_copy(modified_at, recorded.modified_at))
    }
}

/// What prevents a file from having its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Obstacle {
    /// A folder has the name.
    Folder,
    /// This parent is a file.
    ParentIsFile(String),
    /// This parent is a link, which could lead anywhere.
    ParentIsLink(String),
}

impl Obstacle {
    pub(crate) fn to_error(&self, folder: &OutputDisk, path: RelativePath<'_>) -> PublishError {
        let shown = |path: &str| folder.path_of(path).display().to_string();
        PublishError::new(match self {
            Self::Folder => format!(
                "'{}' is a folder that publishing did not make, or it has other files in it, so a file \
                 cannot replace it",
                shown(path.as_str())
            ),
            Self::ParentIsFile(parent) => {
                format!(
                    "'{}' is a file, so it cannot have files in it",
                    shown(parent)
                )
            }
            Self::ParentIsLink(parent) => format!(
                "'{}' is a link, and publishing does not change what links lead to",
                shown(parent)
            ),
        })
    }
}

/// What is at the path of a file, as far as its size and time tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Look {
    Blocked(Obstacle),
    Seen(Seen),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FolderState {
    Missing,
    Folder,
    Blocked(Obstacle),
}

/// An output folder on disk.
#[derive(Debug)]
pub(crate) struct OutputDisk {
    root: PathBuf,
    /// What is at the paths of folders in it, so that each is looked at once.
    folders: HashMap<String, FolderState>,
    /// How the disk spells the paths of folders in it, for those that [`Self::path_on_disk`] looked at.
    spellings: HashMap<String, String>,
    /// The names in the folders that [`Self::path_on_disk`] listed, by the same names in lower case.
    listings: HashMap<String, HashMap<String, Vec<String>>>,
    /// The name of a copy that is not complete yet. No other database uses it.
    unfinished: String,
}

impl OutputDisk {
    /// Fails if `root` is not a folder.
    pub(crate) fn new(root: &Path, files_folder: &FilesFolder) -> Result<Self, EngineError> {
        let state = match fs::metadata(root) {
            Ok(metadata) if metadata.is_dir() => FolderState::Folder,
            Ok(_) => return Err(engine_file(root)(ErrorKind::NotADirectory.into())),
            Err(cause) if cause.kind() == ErrorKind::NotFound => FolderState::Missing,
            Err(cause) => return Err(engine_file(root)(cause)),
        };
        Ok(Self {
            root: root.to_owned(),
            folders: HashMap::from([(String::new(), state)]),
            spellings: HashMap::from([(String::new(), String::new())]),
            listings: HashMap::new(),
            unfinished: format!(".facts-{}.tmp", files_folder.id()),
        })
    }

    fn path_of(&self, path: &str) -> PathBuf {
        let mut full_path = self.root.clone();
        full_path.extend(path.split('/').filter(|part| !part.is_empty()));
        full_path
    }

    /// Creates the folder itself.
    pub(crate) fn create(&mut self) -> Result<(), EngineError> {
        fs::create_dir_all(&self.root).map_err(engine_file(&self.root))?;
        self.folders.insert(String::new(), FolderState::Folder);
        Ok(())
    }

    fn folder_state(&mut self, folder: &str) -> Result<FolderState, PublishError> {
        if let Some(known) = self.folders.get(folder) {
            return Ok(known.clone());
        }
        let parent = self.folder_state(parent_of(folder))?;
        let state = if parent == FolderState::Folder {
            let full_path = self.path_of(folder);
            match Seen::at(&full_path)? {
                Seen::Nothing => FolderState::Missing,
                Seen::Folder => FolderState::Folder,
                Seen::File { .. } => {
                    FolderState::Blocked(Obstacle::ParentIsFile(folder.to_owned()))
                }
                Seen::Other => FolderState::Blocked(Obstacle::ParentIsLink(folder.to_owned())),
            }
        } else {
            parent
        };
        self.folders.insert(folder.to_owned(), state.clone());
        Ok(state)
    }

    pub(crate) fn look(&mut self, path: RelativePath<'_>) -> Result<Look, PublishError> {
        Ok(match self.folder_state(parent_of(path.as_str()))? {
            FolderState::Missing => Look::Seen(Seen::Nothing),
            FolderState::Blocked(obstacle) => Look::Blocked(obstacle),
            FolderState::Folder => match Seen::at(&self.path_of(path.as_str()))? {
                Seen::Folder => Look::Blocked(Obstacle::Folder),
                seen @ (Seen::Nothing | Seen::File { .. } | Seen::Other) => Look::Seen(seen),
            },
        })
    }

    /// Finds out how the disk spells `path`, where a file exists. Only the case can differ, on systems
    /// that ignore it. Each folder is listed only once, so use this only before anything changes.
    pub(crate) fn path_on_disk(&mut self, path: RelativePath<'_>) -> Result<String, PublishError> {
        let folder = self.folder_on_disk(parent_of(path.as_str()))?;
        self.entry_on_disk(&folder, name_of(path.as_str()))
    }

    fn folder_on_disk(&mut self, folder: &str) -> Result<String, PublishError> {
        if let Some(known) = self.spellings.get(folder) {
            return Ok(known.clone());
        }
        let parent = self.folder_on_disk(parent_of(folder))?;
        let found = self.entry_on_disk(&parent, name_of(folder))?;
        self.spellings.insert(folder.to_owned(), found.clone());
        Ok(found)
    }

    fn entry_on_disk(&mut self, folder: &str, name: &str) -> Result<String, PublishError> {
        let full_path = self.path_of(&in_folder(folder, name));
        if !self.listings.contains_key(folder) {
            let listing = list_by_name(&self.path_of(folder))
                .map_err(|cause| PublishError::of_file(&full_path, cause))?;
            self.listings.insert(folder.to_owned(), listing);
        }
        let spellings = self
            .listings
            .get(folder)
            .and_then(|listing| listing.get(&without_case(name)))
            .map_or(&[][..], Vec::as_slice);
        // Nothing can be listed if the system has yet another idea of the same name. Taking it for two
        // files could then delete the one to keep.
        spellings
            .iter()
            .find(|spelling| *spelling == name)
            .or(spellings.first())
            .map(|spelling| in_folder(folder, spelling))
            .ok_or_else(|| {
                PublishError::new(format!(
                    "the name of '{}' on disk cannot be found",
                    full_path.display()
                ))
            })
    }

    /// Whether the folder at `path` will be empty once the files in `going` are deleted. Only folders in
    /// `ours` can be deleted. Both have names as [`as_on_disk`] returns them.
    pub(crate) fn will_be_empty(
        &self,
        path: &str,
        going: &HashSet<String>,
        ours: &HashSet<String>,
    ) -> Result<bool, PublishError> {
        if !ours.contains(&as_on_disk(path)) {
            return Ok(false);
        }
        let full_path = self.path_of(path);
        let failed = |cause| PublishError::of_file(&full_path, cause);
        for entry in fs::read_dir(&full_path).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                return Ok(false);
            };
            let is_going = if entry.file_type().map_err(failed)?.is_dir() {
                self.will_be_empty(&in_folder(path, name), going, ours)?
            } else {
                name == self.unfinished || going.contains(&as_on_disk(&in_folder(path, name)))
            };
            if !is_going {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Finds out which of `recorded` the file at `path` still is. Reads it only if its size and time do
    /// not tell, or if `hashing` says so.
    pub(crate) fn find_content(
        &self,
        path: RelativePath<'_>,
        seen: Seen,
        recorded: &[FileMeta],
        hashing: FileHashing,
        cancelled: &AtomicBool,
    ) -> Result<Option<Hash>, Stop> {
        let Seen::File { size, modified_at } = seen else {
            return Ok(None);
        };
        let mut same_size = recorded.iter().filter(|meta| meta.size == size).peekable();
        if same_size.peek().is_none() {
            return Ok(None);
        }
        if hashing == FileHashing::IfSizeOrTimeChanged {
            let same_time: HashSet<Hash> = same_size
                .clone()
                .filter(|meta| is_time_of_copy(modified_at, meta.modified_at))
                .map(|meta| meta.hash)
                .collect();
            if same_time.len() == 1 {
                return Ok(same_time.into_iter().next());
            }
        }
        let file = InputFile::open_anywhere(&self.path_of(path.as_str()))?;
        let hash = file.hash(cancelled)?.hash;
        Ok(same_size
            .find(|meta| meta.hash == hash)
            .map(|meta| meta.hash))
    }

    /// Deletes what a crash left behind in `folder`.
    pub(crate) fn delete_unfinished(&mut self, folder: &str) {
        if matches!(self.folder_state(folder), Ok(FolderState::Folder)) {
            ignore_failure(fs::remove_file(self.path_of(folder).join(&self.unfinished)));
        }
    }

    /// Deletes those of `folders` that are empty. A folder must come after those in it.
    pub(crate) fn delete_empty_folders<'a>(
        &mut self,
        folders: impl IntoIterator<Item = &'a String>,
    ) {
        for folder in folders {
            self.delete_empty_folder(folder);
        }
    }

    /// Deletes `folder` if it is empty and not a link.
    fn delete_empty_folder(&mut self, folder: &str) {
        let full_path = self.path_of(folder);
        if matches!(self.folder_state(folder), Ok(FolderState::Folder))
            && fs::symlink_metadata(&full_path).is_ok_and(|metadata| metadata.is_dir())
        {
            // It fails if anything is in it.
            ignore_failure(fs::remove_dir(full_path));
        }
    }

    pub(crate) fn delete_file(
        &self,
        path: RelativePath<'_>,
        seen: Seen,
    ) -> Result<(), PublishError> {
        let full_path = self.path_of(path.as_str());
        require_same(&full_path, seen)?;
        fs::remove_file(&full_path).map_err(|cause| PublishError::of_file(&full_path, cause))
    }

    /// Gives a file the name that it should have, if only its case differs.
    pub(crate) fn rename(
        &self,
        from: RelativePath<'_>,
        to: RelativePath<'_>,
        seen: Seen,
    ) -> Result<(), PublishError> {
        let from = self.path_of(from.as_str());
        require_same(&from, seen)?;
        fs::rename(&from, self.path_of(to.as_str()))
            .map_err(|cause| PublishError::of_file(&from, cause))
    }

    /// Gives a file with the right content the time that was recorded. If that fails, the next publish
    /// hashes the file again.
    pub(crate) fn set_time(&self, path: RelativePath<'_>, seen: Seen, time: Timestamp) {
        let full_path = self.path_of(path.as_str());
        let Some(time) = time.to_system_time() else {
            return;
        };
        if Seen::at(&full_path).is_ok_and(|now| now == seen) {
            let file = OpenOptions::new()
                .read(true)
                .write(cfg!(windows))
                .open(full_path);
            ignore_failure(file.and_then(|file| file.set_modified(time)));
        }
    }

    /// Copies `source` over what was `seen` at `path`. Nobody ever sees half a file.
    pub(crate) fn write(
        &mut self,
        source: &SourceFile<'_>,
        seen: Seen,
        cancelled: &AtomicBool,
    ) -> Result<(), Stop> {
        let full_path = self.path_of(source.path.as_str());
        let folder = self.path_of(parent_of(source.path.as_str()));
        fs::create_dir_all(&folder).map_err(engine_file(&folder))?;
        for created in parents_of(source.path.as_str()) {
            self.folders.insert(created.to_owned(), FolderState::Folder);
        }
        let unfinished = folder.join(&self.unfinished);
        // This one failed to be deleted before.
        ignore_failure(fs::remove_file(&unfinished));
        let copy = || -> Result<(), Stop> {
            let copy = copy_content(&source.full_path(), &unfinished, cancelled)?;
            let failed = engine_file(&unfinished);
            let copied = copy.metadata().map_err(&failed)?.len();
            if i64::try_from(copied).ok() != Some(source.meta.size) {
                return Err(source.changed().into());
            }
            if let Some(time) = source.meta.modified_at.to_system_time() {
                copy.set_modified(time).map_err(&failed)?;
            }
            if !source.files_folder.is_temporary() {
                // Otherwise a crash could leave a file that looks like the user edited it.
                copy.sync_all().map_err(&failed)?;
            }
            drop(copy);
            require_same(&full_path, seen)?;
            #[cfg(windows)]
            delete_folder_link(&full_path)?;
            fs::rename(&unfinished, &full_path)
                .map_err(|cause| PublishError::of_file(&full_path, cause))?;
            Ok(())
        };
        let result = copy();
        if result.is_err() {
            ignore_failure(fs::remove_file(&unfinished));
        }
        result
    }
}

/// Returns the names in `folder` by the same names in lower case.
fn list_by_name(folder: &Path) -> io::Result<HashMap<String, Vec<String>>> {
    let mut names: HashMap<String, Vec<String>> = HashMap::new();
    for entry in fs::read_dir(folder)? {
        // The facts have no file whose name is not valid text.
        if let Ok(name) = entry?.file_name().into_string() {
            names.entry(without_case(&name)).or_default().push(name);
        }
    }
    Ok(names)
}

/// Deletes a link to a folder, which a file cannot replace on Windows.
#[cfg(windows)]
fn delete_folder_link(path: &Path) -> Result<(), PublishError> {
    use std::os::windows::fs::FileTypeExt as _;

    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink_dir() => {
            fs::remove_dir(path).map_err(|cause| PublishError::of_file(path, cause))
        }
        Ok(_) | Err(_) => Ok(()),
    }
}

/// A file of the engine to copy.
#[derive(Debug)]
pub(crate) struct SourceFile<'a> {
    pub(crate) files_folder: &'a FilesFolder,
    pub(crate) by: FileWriterId,
    pub(crate) index: u32,
    pub(crate) path: RelativePath<'a>,
    pub(crate) meta: FileMeta,
}

impl SourceFile<'_> {
    fn full_path(&self) -> PathBuf {
        self.files_folder.path_of(self.by, self.index, self.path)
    }

    fn changed(&self) -> PublishError {
        PublishError::new(format!(
            "'{}' is no longer the file that was recorded",
            self.full_path().display()
        ))
    }

    /// Checks that the file is still the one that was recorded. Reads it only if its size or time is
    /// another, or if `hashing` says so.
    pub(crate) fn check(&self, hashing: FileHashing, cancelled: &AtomicBool) -> Result<(), Stop> {
        let file = InputFile::open_anywhere(&self.full_path())?;
        if hashing == FileHashing::IfSizeOrTimeChanged && file.matches(&self.meta) {
            return Ok(());
        }
        if file.hash(cancelled)?.hash == self.meta.hash {
            Ok(())
        } else {
            Err(self.changed().into())
        }
    }
}

fn require_same(full_path: &Path, seen: Seen) -> Result<(), PublishError> {
    if Seen::at(full_path)? == seen {
        Ok(())
    } else {
        Err(PublishError::new(format!(
            "'{}' was changed while publishing",
            full_path.display()
        )))
    }
}

/// Whether `found` is `recorded` as a file system saved it. Many keep less of a time than the engine
/// does: FAT only every other second.
fn is_time_of_copy(found: Timestamp, recorded: Timestamp) -> bool {
    /// In ticks: 1 µs, 1 ms, 10 ms, 1 s and 2 s.
    const STEPS: [i64; 5] = [10, 10_000, 100_000, 10_000_000, 20_000_000];

    let distance = found.0.abs_diff(recorded.0);
    distance == 0
        || STEPS
            .iter()
            .any(|&step| found.0.rem_euclid(step) == 0 && distance < step.unsigned_abs())
}

/// Returns the folder that a file or folder is in. It is empty for the output folder itself.
pub(crate) fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// Returns every folder that `path` is in, the innermost first, without the output folder itself.
pub(crate) fn parents_of(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(parent_of(path)), |folder| Some(parent_of(folder)))
        .take_while(|folder| !folder.is_empty())
}

/// Returns the last part of a path.
pub(crate) fn name_of(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

pub(crate) fn in_folder(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_can_be_less_exact_after_copying() {
        let recorded = Timestamp(638_712_345_678_912_345);
        for found in [
            638_712_345_678_912_345,
            638_712_345_678_912_340,
            638_712_345_678_910_000,
            638_712_345_678_900_000,
            638_712_345_670_000_000,
            638_712_345_680_000_000,
            638_712_345_660_000_000,
        ] {
            assert!(is_time_of_copy(Timestamp(found), recorded), "{found}");
        }
        for found in [
            638_712_345_678_912_346,
            638_712_345_678_912_300,
            638_712_345_690_000_000,
            638_712_345_650_000_000,
        ] {
            assert!(!is_time_of_copy(Timestamp(found), recorded), "{found}");
        }
    }

    #[test]
    fn folders_overlap_if_one_is_in_the_other() {
        let place = |path: &str| FolderPlace::of(Path::new(path));
        assert!(place("no/a").overlaps(&place("no/a")));
        assert!(place("no/a").overlaps(&place("no/a/b")));
        assert!(place("no/a/b/../..").overlaps(&place("no/a/b")));
        assert!(!place("no/a").overlaps(&place("no/ab")));
        assert!(!place("no/a").overlaps(&place("no/b")));
    }
}

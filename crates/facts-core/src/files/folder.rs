//! The folder that holds the files that jobs and change sets wrote.

use std::fs::{self, DirBuilder, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use crate::database::FilesId;
use crate::error::EngineError;
use crate::files::names::{folder_of, path_on_disk};
use crate::relative_path::RelativePath;
use crate::value::FileWriterId;

/// The file that says which database a folder belongs to.
const ID_FILE: &str = "facts-files-id";

/// Whose files are in a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FoundFolder {
    /// It does not exist, or has no id.
    WithoutId,
    Ours,
    /// It has the id of another database.
    OfAnother,
}

/// The folder of one database.
#[derive(Debug)]
pub struct FilesFolder {
    root: PathBuf,
    /// Where change sets have their locks.
    locks: PathBuf,
    is_temporary: bool,
    id: FilesId,
}

impl FilesFolder {
    pub(crate) fn new(root: PathBuf, locks: PathBuf, id: FilesId) -> Self {
        Self {
            root,
            locks,
            is_temporary: false,
            id,
        }
    }

    /// The folder of a database that is gone when its engine closes. The engine then deletes the folder.
    pub(crate) fn temporary(id: FilesId) -> Self {
        let root = std::env::temp_dir().join(format!("facts-{id}"));
        Self {
            locks: root.join("locks"),
            root,
            is_temporary: true,
            id,
        }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn locks(&self) -> &Path {
        &self.locks
    }

    pub(crate) fn id(&self) -> FilesId {
        self.id
    }

    pub(crate) fn is_temporary(&self) -> bool {
        self.is_temporary
    }

    pub(crate) fn delete_if_temporary(&self) {
        if self.is_temporary() {
            ignore_failure(fs::remove_dir_all(&self.root));
        }
    }

    pub(crate) fn folder_of(&self, writer: FileWriterId) -> PathBuf {
        let (folder, id) = folder_of(writer);
        self.root.join(folder).join(id.to_string())
    }

    /// Returns where a written file is.
    #[must_use]
    pub fn path_of(&self, writer: FileWriterId, index: u32, path: RelativePath<'_>) -> PathBuf {
        let mut full_path = self.folder_of(writer);
        full_path.extend(path_on_disk(path, index).split('/'));
        full_path
    }

    /// Finds out whose files the folder has.
    pub(crate) fn find(&self) -> Result<FoundFolder, EngineError> {
        let path = self.root.join(ID_FILE);
        match fs::read_to_string(&path) {
            Ok(text) if text.trim_ascii_end() == self.id.to_string() => Ok(FoundFolder::Ours),
            Ok(_) => Ok(FoundFolder::OfAnother),
            Err(cause)
                if matches!(
                    cause.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                Ok(FoundFolder::WithoutId)
            }
            Err(cause) => Err(engine_file(&path)(cause)),
        }
    }

    /// Fails unless the folder still has the files of its database. Something else can move or replace it
    /// at any time.
    pub(crate) fn require_ours(&self) -> Result<(), EngineError> {
        match self.find()? {
            FoundFolder::Ours => Ok(()),
            FoundFolder::WithoutId | FoundFolder::OfAnother => Err(self.missing()),
        }
    }

    /// The error for a folder that is not where it was.
    pub(crate) fn missing(&self) -> EngineError {
        EngineError::NeedsFilesFolder {
            folder: self.root.clone(),
        }
    }

    /// Creates the folder and its id. The id is complete once it has its name.
    pub(crate) fn create(&self) -> Result<(), EngineError> {
        let mut new_folders = Vec::new();
        for folder in self.root.ancestors() {
            if folder.try_exists().map_err(engine_file(folder))? {
                break;
            }
            new_folders.push(folder);
        }
        self.create_folder(&self.root)?;
        for parent in new_folders.into_iter().filter_map(Path::parent) {
            self.sync_folder(parent)?;
        }
        let path = self.root.join(ID_FILE);
        let unfinished = self.root.join(format!("{ID_FILE}.new"));
        let write = || {
            let mut file = File::create(&unfinished)?;
            writeln!(file, "{}", self.id)?;
            file.sync_all()?;
            fs::rename(&unfinished, &path)
        };
        write().map_err(engine_file(&path))?;
        self.sync_folder(&self.root)
    }

    pub(super) fn create_locks(&self) -> Result<(), EngineError> {
        self.create_folder(&self.locks)
    }

    fn create_folder(&self, folder: &Path) -> Result<(), EngineError> {
        let mut builder = DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        if self.is_temporary() {
            // Everyone can look into the folder that it is in.
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        }
        builder.create(folder).map_err(engine_file(folder))
    }

    /// Forces the names in `folder` to disk, on systems that need it.
    pub(super) fn sync_folder(&self, folder: &Path) -> Result<(), EngineError> {
        if !cfg!(unix) || self.is_temporary() {
            return Ok(());
        }
        match File::open(folder).and_then(|folder| folder.sync_all()) {
            // Some file systems cannot do it.
            Err(cause)
                if matches!(
                    cause.kind(),
                    io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
                ) =>
            {
                Ok(())
            }
            result => result.map_err(engine_file(folder)),
        }
    }
}

pub(super) fn engine_file(path: &Path) -> impl Fn(io::Error) -> EngineError {
    move |cause| EngineError::EngineFile {
        path: path.to_owned(),
        cause,
    }
}

/// Leaves a file that could not be deleted to the next cleanup.
pub(super) fn ignore_failure(result: io::Result<()>) {
    drop(result);
}

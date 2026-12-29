//! Reading files of input folders.

use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

use crate::batch::ValueError;
use crate::engine::check_cancelled;
use crate::error::EngineError;
use crate::relative_path::RelativePath;
use crate::schema::Schema;
use crate::value::{FileMeta, Hash, Hasher, Timestamp};

const BUFFER_SIZE: usize = 65_536;

/// When to hash a file that was recorded before.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FileHashing {
    /// Only if its size or time is another. So an edit that kept both is not noticed.
    #[default]
    IfSizeOrTimeChanged,
    Always,
}

/// How exact the coarsest clock of a file system is, in ticks: FAT counts every two seconds.
const COARSEST_CLOCK: i64 = 20_000_000;

/// The declared input folders of a partition, with their paths on disk if the host gave them.
#[derive(Debug, Clone, Default)]
pub struct InputFolders(Vec<(String, Option<String>)>);

impl InputFolders {
    /// `paths` has one for each folder of `schema`, in its order.
    pub fn new(schema: &Schema, paths: &[Option<&str>]) -> Result<Self, ValueError> {
        let declared = schema.input_folders();
        if paths.len() != declared.len() {
            return Err(ValueError::new(format!(
                "{} paths of input folders were given, but {} folders are declared",
                paths.len(),
                declared.len()
            )));
        }
        Ok(Self(
            declared
                .iter()
                .cloned()
                .zip(paths.iter().map(|path| path.map(ToOwned::to_owned)))
                .collect(),
        ))
    }

    /// Returns the path of a declared folder, or `None` if the host did not give it.
    pub fn path_of(&self, name: &str) -> Result<Option<&str>, ValueError> {
        self.0
            .iter()
            .find(|(declared, _)| declared == name)
            .map(|(_, path)| path.as_deref())
            .ok_or_else(|| ValueError::new(format!("undeclared input folder '{name}'")))
    }

    /// The folders whose paths are known.
    pub(crate) fn known(&self) -> impl Iterator<Item = (&str, &Path)> {
        self.0
            .iter()
            .filter_map(|(name, path)| Some((name.as_str(), Path::new(path.as_deref()?))))
    }
}

/// An open file, before it is hashed.
#[derive(Debug)]
pub struct InputFile {
    full_path: PathBuf,
    file: File,
    size: i64,
    modified_at: Timestamp,
}

impl InputFile {
    /// Opens the file at `path` in the folder `root`. Links cannot lead out of the folder.
    pub fn open(root: &str, path: RelativePath<'_>) -> Result<Self, EngineError> {
        let root = Path::new(root);
        let full_path = root.join(path.as_str());
        let canonical_root = fs::canonicalize(root).map_err(input_file(&full_path))?;
        let canonical_path = fs::canonicalize(&full_path).map_err(input_file(&full_path))?;
        if !canonical_path.starts_with(&canonical_root) {
            return Err(refused(&full_path));
        }
        Self::open_at(canonical_path, full_path)
    }

    /// Opens a file at `path`. Errors name it `full_path`.
    pub(super) fn open_at(path: PathBuf, full_path: PathBuf) -> Result<Self, EngineError> {
        // Opening something else than a file could wait forever.
        let metadata = fs::metadata(&path).map_err(input_file(&full_path))?;
        if !metadata.is_file() {
            return Err(refused(&full_path));
        }
        let file = File::open(path).map_err(input_file(&full_path))?;
        let (size, modified_at) = stamp_of(&file, &full_path)?;
        Ok(Self {
            full_path,
            file,
            size,
            modified_at,
        })
    }

    /// Opens a file wherever it is.
    pub(crate) fn open_anywhere(full_path: &Path) -> Result<Self, EngineError> {
        Self::open_at(full_path.to_owned(), full_path.to_owned())
    }

    /// Whether the file is still the one that `saved` describes, going by its size and time.
    #[must_use]
    pub fn matches(&self, saved: &FileMeta) -> bool {
        !saved.hash_again && saved.size == self.size && saved.modified_at == self.modified_at
    }

    /// Hashes the file. Fails if it changes meanwhile.
    pub fn hash(mut self, cancelled: &AtomicBool) -> Result<FileMeta, EngineError> {
        // A later change could have the same time, and nobody would notice.
        let now = Timestamp::of(SystemTime::now()).unwrap_or(self.modified_at);
        let hash_again = now.0.saturating_sub(self.modified_at.0) < COARSEST_CLOCK;

        let failed = input_file(&self.full_path);
        let (hash, size) = hash_all(&mut self.file, cancelled, &failed)?;
        if size != self.size || stamp_of(&self.file, &self.full_path)? != (size, self.modified_at) {
            return Err(refused(&self.full_path));
        }
        Ok(FileMeta {
            size,
            modified_at: self.modified_at,
            hash,
            hash_again,
        })
    }
}

/// Hashes the rest of `file`, and returns its size too.
pub(super) fn hash_all(
    file: &mut File,
    cancelled: &AtomicBool,
    failed: impl Fn(io::Error) -> EngineError,
) -> Result<(Hash, i64), EngineError> {
    let mut hasher = Hasher::new();
    let mut buffer = vec![0; BUFFER_SIZE];
    let mut size = 0_i64;
    loop {
        check_cancelled(cancelled)?;
        let read = match file.read(&mut buffer) {
            Ok(0) => return Ok((hasher.finish(), size)),
            Ok(read) => buffer.get(..read).unwrap_or_default(),
            Err(cause) if cause.kind() == io::ErrorKind::Interrupted => continue,
            Err(cause) => return Err(failed(cause)),
        };
        hasher.update(read);
        size = i64::try_from(read.len())
            .ok()
            .and_then(|read| size.checked_add(read))
            .ok_or_else(|| EngineError::internal("the size of a file overflows"))?;
    }
}

/// Returns the size and time in `metadata`, or `None` if they cannot be represented.
pub(super) fn size_and_time(metadata: &Metadata) -> io::Result<Option<(i64, Timestamp)>> {
    let modified_at = Timestamp::of(metadata.modified()?);
    Ok(i64::try_from(metadata.len()).ok().zip(modified_at))
}

fn stamp_of(file: &File, full_path: &Path) -> Result<(i64, Timestamp), EngineError> {
    file.metadata()
        .and_then(|metadata| size_and_time(&metadata))
        .map_err(input_file(full_path))?
        .ok_or_else(|| refused(full_path))
}

fn input_file(full_path: &Path) -> impl Fn(io::Error) -> EngineError {
    move |cause| EngineError::InputFile {
        path: full_path.to_owned(),
        cause: Some(cause),
    }
}

/// The error of a file that is not a file inside its folder, or that changes while it is read.
fn refused(full_path: &Path) -> EngineError {
    EngineError::InputFile {
        path: full_path.to_owned(),
        cause: None,
    }
}

//! Comparing the files of facts with those on disk, and finding the facts of a file.

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::batch::{BatchRow, FactBatch};
use crate::database::{Database, FilePlace, StoredFile};
use crate::engine::{Engine, check_cancelled, in_read_transaction, in_transaction};
use crate::error::EngineError;
use crate::files::{
    FileHashing, FilesFolder, InputFile, InputFolders, OutputFolders, WrittenPath,
    parse_written_path,
};
use crate::relative_path::{RelativePath, RelativePathBuf, without_case};
use crate::rows::{JobReference, ToRead};
use crate::save_plan::{check_count, key_of};
use crate::schema::{
    FactId, Kind, KindId, PartitionId, PropertyId, PropertyType, Schema, properties_with_ids,
};
use crate::validation::{fact_kind_of, rows_of, value_of};
use crate::value::{FileMeta, FileOrigin, FileWriterId, Hash, Hasher, Value};
use crate::written_files::is_busy;

/// What is wrong with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileProblem {
    Missing,
    /// Its content is not what was recorded.
    Changed,
    /// Nobody knows, because it cannot be read or its input folder is not configured.
    CannotRead,
}

/// Goes through the files of the current facts of a partition, page by page.
#[derive(Debug, Default)]
pub struct FileCheck {
    /// The kind to go on with, and the last fact of it that was checked.
    next: Position,
    /// What was checked already, because several facts can have the same file.
    checked: HashSet<Hash>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Position {
    kind: usize,
    after: Option<FactId>,
}

/// A page of files to check.
#[derive(Debug)]
pub struct RecordedFiles {
    files: Vec<RecordedFile>,
    next: Position,
    files_folder: Arc<FilesFolder>,
}

/// A file that a current fact has.
#[derive(Debug)]
struct RecordedFile {
    kind: KindId,
    property: PropertyId,
    file: StoredFile,
    /// Is the same for the same file with the same content.
    id: Hash,
}

/// A page of files that were compared with those on disk.
#[derive(Debug)]
pub struct CheckedFiles {
    files: Vec<CheckedFile>,
    next: Position,
}

#[derive(Debug)]
struct CheckedFile {
    recorded: RecordedFile,
    full_path: PathBuf,
    found: Found,
}

#[derive(Debug)]
enum Found {
    Unchanged,
    /// It has the same content, but another time.
    OtherTime(FileMeta),
    Problem(FileProblem),
}

/// A file that is not as it was recorded.
#[derive(Debug)]
pub struct ChangedFile {
    pub file: StoredFile,
    /// Empty if its input folder is not configured.
    pub full_path: PathBuf,
    pub problem: FileProblem,
    /// The job that wrote it, or `None` if it is from an input folder or a manual entry.
    pub job: Option<JobReference>,
}

/// One page of changed files.
#[derive(Debug)]
pub struct ChangedFiles {
    pub files: Vec<ChangedFile>,
    /// The keys of their jobs, by the kind of the anchor facts.
    pub job_keys: Vec<(KindId, FactBatch)>,
    /// Whether every file was checked.
    pub is_last: bool,
}

/// How many facts to read at once when their files are only counted.
const ROWS_TO_COUNT: u32 = 1000;

impl FileCheck {
    /// How many files were checked. A file that several facts have counts once.
    #[must_use]
    pub fn checked_count(&self) -> u32 {
        u32::try_from(self.checked.len()).unwrap_or(u32::MAX)
    }
}

impl<D: Database> Engine<D> {
    /// Counts the files that a [`FileCheck`] of the partition would check now.
    pub fn count_recorded_files(
        &mut self,
        partition: PartitionId,
        cancelled: &AtomicBool,
    ) -> Result<u32, EngineError> {
        let mut check = FileCheck::default();
        while check.next.kind < self.schema.kinds().len() {
            let page = self.recorded_files(partition, &check, ROWS_TO_COUNT, cancelled)?;
            check.next = page.next;
            check.checked.extend(page.files.iter().map(|file| file.id));
        }
        Ok(check.checked_count())
    }

    /// Reads the next files of `check`. Check them without the engine, and then call
    /// [`Self::changed_files`].
    pub fn recorded_files(
        &mut self,
        partition: PartitionId,
        check: &FileCheck,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<RecordedFiles, EngineError> {
        self.check_page(max_rows, cancelled)?;
        let mut page = RecordedFiles {
            files: Vec::new(),
            next: check.next,
            files_folder: Arc::clone(self.require_ready()?),
        };
        let Some(kind) = self.schema.kinds().get(check.next.kind) else {
            return Ok(page);
        };
        let kind_id = kind_id_of(check.next.kind)?;
        let mut after = None;
        if has_files(kind) {
            let facts = self.database.current_page(
                partition,
                kind_id,
                None,
                check.next.after,
                max_rows,
                cancelled,
            )?;
            after = facts.next_after;
            let mut on_page = HashSet::new();
            for row in rows_of(&facts.facts) {
                for (property, _) in properties_with_ids(&kind.properties) {
                    let Value::File { origin, path, meta } =
                        value_of(row, property).map_err(EngineError::internal)?
                    else {
                        continue;
                    };
                    let id = id_of_file(origin, path, &meta);
                    if !check.checked.contains(&id) && on_page.insert(id) {
                        page.files.push(RecordedFile {
                            kind: kind_id,
                            property,
                            file: StoredFile::new(origin, path, meta),
                            id,
                        });
                    }
                }
            }
        }
        page.next = if after.is_some() {
            Position {
                kind: check.next.kind,
                after,
            }
        } else {
            Position {
                kind: check.next.kind.saturating_add(1),
                after: None,
            }
        };
        Ok(page)
    }

    /// Returns those of `checked` that changed, and lets `check` go on after them. Saves the new times of
    /// those that did not, unless the database is busy: then the next check hashes them again. A
    /// cancelled call leaves `check` as it was.
    pub fn changed_files(
        &mut self,
        partition: PartitionId,
        check: &mut FileCheck,
        checked: CheckedFiles,
        cancelled: &AtomicBool,
    ) -> Result<ChangedFiles, EngineError> {
        self.require_ready()?;
        let times: Vec<_> = checked
            .files
            .iter()
            .filter_map(|file| match file.found {
                Found::OtherTime(meta) => Some((&file.recorded.file, meta)),
                Found::Unchanged | Found::Problem(_) => None,
            })
            .collect();
        let schema = &self.schema;
        if !times.is_empty() {
            let updated = in_transaction(&mut self.database, |database| {
                for (file, meta) in &times {
                    let place = (file.origin(), file.path.as_path());
                    update_time(database, schema, partition, place, meta)?;
                }
                Ok(())
            });
            if let Err(error) = updated
                && !is_busy(&error)
            {
                return Err(error);
            }
        }
        // Cancelling also ends the wait for a busy database.
        check_cancelled(cancelled)?;

        let mut ids = Vec::new();
        let is_last = checked.next.kind >= schema.kinds().len();
        let next = checked.next;
        let changed = in_read_transaction(&mut self.database, |database| {
            let mut files = Vec::new();
            let mut attempts = Vec::new();
            for file in checked.files {
                let id = file.recorded.id;
                let Found::Problem(problem) = file.found else {
                    ids.push(id);
                    continue;
                };
                check_cancelled(cancelled)?;
                // A fact may have got another file since it was read.
                if !is_recorded(database, partition, &file.recorded)? {
                    continue;
                }
                ids.push(id);
                if let FileOrigin::Written {
                    by: FileWriterId::Attempt(attempt),
                    ..
                } = file.recorded.file.origin()
                {
                    attempts.push((files.len(), attempt));
                }
                files.push(ChangedFile {
                    file: file.recorded.file,
                    full_path: file.full_path,
                    problem,
                    job: None,
                });
            }
            let (positions, attempts): (Vec<usize>, Vec<_>) = attempts.into_iter().unzip();
            check_cancelled(cancelled)?;
            let jobs = database.jobs_of_attempts(&attempts)?;
            check_count(&jobs, attempts.len())?;
            let mut job_keys = ToRead::default();
            for (position, job) in positions.into_iter().zip(jobs) {
                let job = job_keys.add_job(schema, job)?;
                let file = files
                    .get_mut(position)
                    .ok_or_else(|| EngineError::internal("a changed file is missing"))?;
                file.job = Some(job);
            }
            Ok(ChangedFiles {
                files,
                job_keys: job_keys.read_keys(database, partition, cancelled)?,
                is_last,
            })
        })?;
        check.next = next;
        check.checked.extend(ids);
        Ok(changed)
    }

    /// Returns what current facts know about a file of an input folder. It is empty if none has it.
    pub fn known_input_files(
        &mut self,
        partition: PartitionId,
        folder: &str,
        path: RelativePath<'_>,
    ) -> Result<Vec<FileMeta>, EngineError> {
        self.require_ready()?;
        let origin = FileOrigin::InputFolder(folder);
        let mut known = Vec::new();
        for (kind, property) in file_properties(&self.schema) {
            // Only what the host records has files of input folders.
            if self.schema.maker_of(kind).is_some() {
                continue;
            }
            let place = FilePlace {
                kind,
                property,
                origin,
                path,
            };
            let facts = self.database.facts_with_file(partition, &place)?;
            for row in rows_of(&facts) {
                if let Value::File { meta, .. } =
                    value_of(row, property).map_err(EngineError::internal)?
                {
                    known.push(meta);
                }
            }
        }
        Ok(known)
    }

    /// Returns the current facts of `partition` that have the file at `full_path`, by kind. It is empty
    /// if the engine does not know the file. A file of an output folder counts by its name only, so it
    /// can be edited, and several facts have it if their names collide.
    pub fn facts_by_file(
        &mut self,
        partition: PartitionId,
        folders: &InputFolders,
        outputs: &OutputFolders,
        full_path: &Path,
    ) -> Result<Vec<(KindId, FactBatch)>, EngineError> {
        let files_folder = Arc::clone(self.require_ready()?);
        let mut paths = HashSet::new();
        for path in relative_paths(files_folder.root(), full_path) {
            if let Some(written) = parse_written_path(path.as_str()) {
                paths.insert(PathInFolder::Written(written));
            }
        }
        for (name, root) in folders.known() {
            for path in relative_paths(root, full_path) {
                paths.insert(PathInFolder::Input(name, path));
            }
        }

        let published = published_as(&self.schema, outputs, full_path);

        let schema = &self.schema;
        in_read_transaction(&mut self.database, |database| {
            let mut found: Vec<(KindId, FactBatch)> = Vec::new();
            // Two properties of a fact can have the same file.
            let mut keys = HashSet::new();
            for (kind, property) in file_properties(schema) {
                let mut facts = FactBatch::new(schema);
                let mut with_file = Vec::new();
                for path in &paths {
                    let (origin, path) = path.parts();
                    let place = FilePlace {
                        kind,
                        property,
                        origin,
                        path,
                    };
                    with_file.push(database.facts_with_file(partition, &place)?);
                }
                if let Some(names) = published.get(&(kind, property)) {
                    let mut ids = Vec::new();
                    for (fact, path) in database.current_file_paths(partition, kind, property)? {
                        if names.contains(&without_case(path.as_str())) {
                            ids.push(fact);
                        }
                    }
                    with_file.push(database.facts_by_id(partition, kind, &ids)?);
                }
                for row in with_file.iter().flat_map(rows_of) {
                    if keys.insert((kind, key_of_row(row)?)) {
                        facts.add_copy(row).map_err(EngineError::internal)?;
                    }
                }
                if !facts.is_empty() {
                    found.push((kind, facts));
                }
            }
            Ok(found)
        })
    }
}

/// Returns the names in lower case that the file at `full_path` has in output folders, for each
/// property that they get files from.
fn published_as(
    schema: &Schema,
    outputs: &OutputFolders,
    full_path: &Path,
) -> HashMap<(KindId, PropertyId), HashSet<String>> {
    let mut published: HashMap<_, HashSet<String>> = HashMap::new();
    for (name, root) in outputs.known() {
        let paths = relative_paths(root, full_path);
        let folders = schema.output_folders().iter();
        for folder in folders.filter(|folder| folder.name == name) {
            for property in &folder.files {
                let names = paths.iter().map(|path| without_case(path.as_str()));
                published.entry(*property).or_default().extend(names);
            }
        }
    }
    published
}

impl RecordedFile {
    fn place(&self) -> FilePlace<'_> {
        FilePlace {
            kind: self.kind,
            property: self.property,
            origin: self.file.origin(),
            path: self.file.path.as_path(),
        }
    }
}

impl RecordedFiles {
    /// Compares the files with those on disk. Hashes only those that `hashing` says.
    pub fn check(
        self,
        folders: &InputFolders,
        hashing: FileHashing,
        cancelled: &AtomicBool,
    ) -> Result<CheckedFiles, EngineError> {
        let files = self
            .files
            .into_iter()
            .map(|recorded| {
                check_cancelled(cancelled)?;
                let file = &recorded.file;
                let (full_path, opened) = match file.origin() {
                    FileOrigin::InputFolder(name) => match folders.path_of(name)? {
                        Some(root) => (
                            Path::new(root).join(file.path.as_str()),
                            Path::new(root)
                                .is_dir()
                                .then(|| InputFile::open(root, file.path.as_path())),
                        ),
                        None => (PathBuf::new(), None),
                    },
                    FileOrigin::Written { by, index } => {
                        let full_path = self.files_folder.path_of(by, index, file.path.as_path());
                        let opened = InputFile::open_anywhere(&full_path);
                        (full_path, Some(opened))
                    }
                };
                let found = match opened {
                    Some(opened) => compare(file, opened, hashing, cancelled)?,
                    None => Found::Problem(FileProblem::CannotRead),
                };
                Ok(CheckedFile {
                    recorded,
                    full_path,
                    found,
                })
            })
            .collect::<Result<_, EngineError>>()?;
        Ok(CheckedFiles {
            files,
            next: self.next,
        })
    }
}

/// Changes the time of a file, and whether to hash it again, in every current fact that has it with the
/// same content.
pub(crate) fn update_time<D: Database>(
    database: &mut D,
    schema: &Schema,
    partition: PartitionId,
    (origin, path): (FileOrigin<'_>, RelativePath<'_>),
    meta: &FileMeta,
) -> Result<(), EngineError> {
    let is_input = matches!(origin, FileOrigin::InputFolder(_));
    for (kind, property) in file_properties(schema) {
        // What a rule makes has only written files, and other facts have only input files.
        if is_input == schema.maker_of(kind).is_some() {
            continue;
        }
        let place = FilePlace {
            kind,
            property,
            origin,
            path,
        };
        database.update_file(partition, &place, meta)?;
    }
    Ok(())
}

/// Whether a current fact has the file with this content.
fn is_recorded<D: Database>(
    database: &mut D,
    partition: PartitionId,
    file: &RecordedFile,
) -> Result<bool, EngineError> {
    let facts = database.facts_with_file(partition, &file.place())?;
    for row in rows_of(&facts) {
        if let Value::File { meta, .. } =
            value_of(row, file.property).map_err(EngineError::internal)?
            && (meta.size, meta.hash) == (file.file.meta.size, file.file.meta.hash)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn compare(
    recorded: &StoredFile,
    opened: Result<InputFile, EngineError>,
    hashing: FileHashing,
    cancelled: &AtomicBool,
) -> Result<Found, EngineError> {
    let hashed = opened.and_then(|file| {
        if hashing == FileHashing::IfSizeOrTimeChanged && file.matches(&recorded.meta) {
            return Ok(None);
        }
        file.hash(cancelled).map(Some)
    });
    Ok(match hashed {
        Ok(None) => Found::Unchanged,
        Ok(Some(mut now)) => {
            // Files that the engine wrote are not meant to change.
            now.hash_again &= matches!(recorded.origin(), FileOrigin::InputFolder(_));
            if now.hash != recorded.meta.hash {
                Found::Problem(FileProblem::Changed)
            } else if now == recorded.meta {
                Found::Unchanged
            } else {
                Found::OtherTime(now)
            }
        }
        Err(EngineError::InputFile {
            cause: Some(cause), ..
        }) if matches!(cause.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Found::Problem(FileProblem::Missing)
        }
        Err(EngineError::InputFile { .. }) => Found::Problem(FileProblem::CannotRead),
        Err(error) => return Err(error),
    })
}

/// A path that a fact can have, with the folder that it is in.
#[derive(Debug, PartialEq, Eq, Hash)]
enum PathInFolder<'a> {
    Input(&'a str, RelativePathBuf),
    Written(WrittenPath),
}

impl PathInFolder<'_> {
    fn parts(&self) -> (FileOrigin<'_>, RelativePath<'_>) {
        match self {
            Self::Input(folder, path) => (FileOrigin::InputFolder(folder), path.as_path()),
            Self::Written(WrittenPath { by, index, path }) => (
                FileOrigin::Written {
                    by: *by,
                    index: *index,
                },
                path.as_path(),
            ),
        }
    }
}

/// Returns the path of `full_path` in the folder `root`, with `/` between its parts. There can be two,
/// because links can lead to both. It is empty if the file is somewhere else.
fn relative_paths(root: &Path, full_path: &Path) -> HashSet<RelativePathBuf> {
    let forms = |path: &Path| {
        [
            std::path::absolute(path).ok(),
            std::fs::canonicalize(path).ok(),
        ]
    };
    let paths = forms(full_path);
    forms(root)
        .iter()
        .flatten()
        .flat_map(|root| {
            paths
                .iter()
                .flatten()
                .filter_map(move |path| with_slashes(path.strip_prefix(root).ok()?))
        })
        .collect()
}

fn with_slashes(path: &Path) -> Option<RelativePathBuf> {
    let parts: Vec<&str> = path
        .components()
        .map(|part| match part {
            Component::Normal(name) => name.to_str(),
            Component::Prefix(_)
            | Component::RootDir
            | Component::CurDir
            | Component::ParentDir => None,
        })
        .collect::<Option<_>>()?;
    RelativePathBuf::new(parts.join("/")).ok()
}

/// Returns a hash that is the same only for the same file with the same content.
fn id_of_file(origin: FileOrigin<'_>, path: RelativePath<'_>, meta: &FileMeta) -> Hash {
    let mut hasher = Hasher::new();
    hasher.update(&meta.size.to_le_bytes());
    hasher.update(&meta.hash.0);
    match origin {
        FileOrigin::InputFolder(name) => {
            // The path of a file has no NUL, so nothing else gives the same bytes.
            hasher.update(b"input\0");
            hasher.update(name.as_bytes());
        }
        FileOrigin::Written { by, index } => {
            let (kind, id) = match by {
                FileWriterId::Attempt(attempt) => (&b"attempt\0"[..], attempt.0),
                FileWriterId::ChangeSet(change_set) => (&b"change set\0"[..], change_set.0),
            };
            hasher.update(kind);
            hasher.update(&id.to_le_bytes());
            hasher.update(&index.to_le_bytes());
        }
    }
    hasher.update(b"\0");
    hasher.update(path.as_str().as_bytes());
    hasher.finish()
}

fn key_of_row(row: BatchRow<'_>) -> Result<Vec<crate::value::Fingerprint>, EngineError> {
    let (_, kind) = fact_kind_of(row).map_err(EngineError::internal)?;
    key_of(kind, row)
}

fn has_files(kind: &Kind) -> bool {
    kind.properties
        .iter()
        .any(|property| property.property_type == PropertyType::File)
}

pub(crate) fn file_properties(schema: &Schema) -> impl Iterator<Item = (KindId, PropertyId)> {
    schema.kinds_with_ids().flat_map(|(kind_id, kind)| {
        properties_with_ids(&kind.properties)
            .filter(|(_, property)| property.property_type == PropertyType::File)
            .map(move |(id, _)| (kind_id, id))
    })
}

fn kind_id_of(index: usize) -> Result<KindId, EngineError> {
    u32::try_from(index)
        .map(KindId)
        .map_err(|error| EngineError::internal(format!("too many kinds: {error}")))
}

//! Publishing: making an output folder match the files of the current facts.
//!
//! Only the reads need the engine. So nobody waits for it while files are compared and copied.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::batch::{FactBatch, ValueError};
use crate::closures::Place;
use crate::database::Database;
use crate::engine::{Engine, check_cancelled, in_read_transaction};
use crate::error::EngineError;
use crate::file_checks::file_properties;
use crate::files::{
    FileHashing, FilesFolder, Look, Obstacle, OutputDisk, PublishError, Seen, SourceFile, Stop,
    as_on_disk, in_folder, name_of, parent_of, parents_of, per_file,
};
use crate::manual_entries::outdated_facts;
use crate::relative_path::{RelativePathBuf, without_case};
use crate::rows::RowPosition;
use crate::running::unsettled_jobs;
use crate::save_plan::check_count;
use crate::schema::{FactId, KindId, OutputFolderId, PartitionId, PropertyId, Schema};
use crate::validation::{rows_of, value_of};
use crate::value::{FileMeta, FileOrigin, FileWriterId, Hash, Value};

/// What to do with files that the user edited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EditedFiles {
    #[default]
    Keep,
    Overwrite,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PublishOptions {
    pub edited_files: EditedFiles,
    /// When to hash files that were recorded before.
    pub hashing: FileHashing,
    /// Whether to return what would happen without changing anything.
    pub dry_run: bool,
}

/// What was done with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishStatus {
    /// It had the current content already.
    Unchanged,
    Added,
    /// It had the content of an older version, or its name differed in case.
    Replaced,
    /// It was edited, and has the current content now.
    Overwritten,
    /// No current fact has it.
    Deleted,
    /// It was edited, and is still there. It has no facts if none has it any longer.
    Edited,
    /// Several facts have files with this name, or it is a file of another partition or fact kind.
    NameCollision,
    Failed,
}

/// Whether the fact of a file is still what its job would output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Freshness {
    /// The job that output it must run, or one that it depends on must.
    pub job_may_run: bool,
    /// The user entered it, and the jobs output something else since.
    pub is_outdated_manual_entry: bool,
}

/// A file of an output folder that is, was or should be from a fact.
#[derive(Debug)]
pub struct PublishedFile {
    pub path: RelativePathBuf,
    pub status: PublishStatus,
    pub freshness: Freshness,
    /// Where its facts are in [`PublishResult::facts`]. It has several only if their names collide.
    pub facts: Vec<RowPosition>,
    /// Why it was not published or deleted.
    pub error: Option<PublishError>,
}

#[derive(Debug)]
pub struct PublishResult {
    /// In the order of their paths, ignoring case.
    pub files: Vec<PublishedFile>,
    /// The current facts of each kind that has files in the folder.
    pub facts: Vec<(KindId, FactBatch)>,
}

/// The files that an output folder should have, and all that it ever had.
#[derive(Debug)]
pub struct FilesToPublish {
    names: Vec<Name>,
    facts: Vec<(KindId, FactBatch)>,
    files_folder: Arc<FilesFolder>,
}

/// A name of files, ignoring case.
#[derive(Debug)]
struct Name {
    /// In lower case.
    key: String,
    current: Option<CurrentFile>,
    /// Every name that differs only in case and that a fact ever had.
    spellings: BTreeSet<RelativePathBuf>,
    /// Every content that a fact ever had under this name.
    recorded: Vec<FileMeta>,
    /// Whose files ever had this name.
    owners: HashSet<FileOwner>,
}

/// The property of a fact that has a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FileOwner {
    fact: FactId,
    kind: KindId,
    property: PropertyId,
}

/// A file that current facts have.
#[derive(Debug)]
struct CurrentFile {
    path: RelativePathBuf,
    /// Every path that the facts have. They differ only in case, and only if names collide.
    paths: HashSet<RelativePathBuf>,
    owners: Vec<FileOwner>,
    facts: Vec<RowPosition>,
    freshness: Freshness,
    /// `None` if names collide.
    source: Option<Source>,
}

/// A file of the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Source {
    by: FileWriterId,
    index: u32,
    meta: FileMeta,
}

/// The files that were compared with those in the output folder.
#[derive(Debug)]
pub struct ComparedFiles {
    files: FilesToPublish,
    /// What is on disk for each name. If the name has a current file, that comes first.
    found: Vec<Vec<FoundFile>>,
    disk: OutputDisk,
    options: PublishOptions,
}

#[derive(Debug)]
struct FoundFile {
    /// The path as the facts spell it, but with the file's own name from the disk, if it is there. So a
    /// folder keeps its name if only the case of that changed.
    path: RelativePathBuf,
    /// The path as the disk spells it, if there is such a file.
    on_disk: Option<String>,
    found: Found,
}

impl FoundFile {
    fn at(path: &RelativePathBuf, found: Found) -> Self {
        Self {
            path: path.clone(),
            on_disk: None,
            found,
        }
    }
}

/// What is on disk at a name.
#[derive(Debug)]
enum Found {
    Nothing,
    /// A file with a content that was recorded under this name.
    Ours(Seen, Hash),
    Edited(Seen),
    /// Another partition or fact kind recorded this content under this name.
    OfAnother,
    Blocked(Obstacle),
    Failed(PublishError),
}

/// What other partitions and fact kinds recorded under the names of edited files.
#[derive(Debug, Default)]
pub struct RecordedElsewhere(HashMap<String, Vec<FileMeta>>);

/// A file to report, with what is left to do.
#[derive(Debug)]
struct Planned {
    file: PublishedFile,
    step: Step,
    /// Files of ours to delete. If `step` writes a file, only once it is there.
    delete: Vec<(RelativePathBuf, Seen)>,
}

#[derive(Debug)]
enum Step {
    Nothing,
    SetTime(Seen, FileMeta),
    /// Only the case of its name changes.
    Rename {
        from: RelativePathBuf,
        seen: Seen,
    },
    Write {
        source: Source,
        seen: Seen,
        /// The name on disk if its case differs.
        rename_from: Option<RelativePathBuf>,
    },
}

impl<D: Database> Engine<D> {
    /// Reads which files `folder` should have. Compare them without the engine.
    pub fn files_to_publish(
        &mut self,
        partition: PartitionId,
        folder: OutputFolderId,
        cancelled: &AtomicBool,
    ) -> Result<FilesToPublish, EngineError> {
        let files_folder = Arc::clone(self.require_ready()?);
        check_cancelled(cancelled)?;
        let schema = &self.schema;
        let properties = schema
            .output_folders()
            .get(folder.index())
            .map(|folder| folder.files.as_slice())
            .ok_or_else(|| ValueError::new(format!("unknown output folder id: {}", folder.0)))?;
        in_read_transaction(&mut self.database, |database| {
            let mut files = FilesToPublish {
                names: Vec::new(),
                facts: Vec::new(),
                files_folder,
            };
            files.read(database, schema, partition, properties, cancelled)?;
            Ok(files)
        })
    }

    /// Reads what else is known about the files in `compared` that look edited.
    pub fn recorded_elsewhere(
        &mut self,
        compared: &ComparedFiles,
        cancelled: &AtomicBool,
    ) -> Result<RecordedElsewhere, EngineError> {
        self.require_ready()?;
        let mut elsewhere: HashMap<String, Vec<FileMeta>> = compared
            .files
            .names
            .iter()
            .zip(&compared.found)
            .filter(|(_, found)| {
                found
                    .iter()
                    .any(|file| matches!(file.found, Found::Edited(Seen::File { .. })))
            })
            .map(|(name, _)| (name.key.clone(), Vec::new()))
            .collect();
        if elsewhere.is_empty() {
            return Ok(RecordedElsewhere::default());
        }
        let schema = &self.schema;
        in_read_transaction(&mut self.database, |database| {
            for (kind, property) in file_properties(schema) {
                check_cancelled(cancelled)?;
                // The other kinds only have files of input folders.
                if schema.maker_of(kind).is_none() {
                    continue;
                }
                for file in database.recorded_files(None, kind, property)? {
                    if let Some(recorded) = elsewhere.get_mut(&without_case(file.path.as_str())) {
                        recorded.push(file.meta);
                    }
                }
            }
            Ok(RecordedElsewhere(elsewhere))
        })
    }
}

/// A file of a current fact.
struct FactFile {
    fact: RowPosition,
    owner: FileOwner,
    path: RelativePathBuf,
    source: Source,
    freshness: Freshness,
}

#[derive(Default)]
struct NameParts {
    current: Vec<FactFile>,
    spellings: BTreeSet<RelativePathBuf>,
    recorded: Vec<FileMeta>,
    owners: HashSet<FileOwner>,
}

/// Finds the names of current files that would have to be a file and a folder at once.
fn names_in_each_other(names: &BTreeMap<String, NameParts>) -> HashSet<String> {
    let is_current = |name: &str| {
        names
            .get(name)
            .is_some_and(|parts| !parts.current.is_empty())
    };
    let mut clashing = HashSet::new();
    for name in names.keys().filter(|name| is_current(name)) {
        for parent in parents_of(name).filter(|parent| is_current(parent)) {
            clashing.insert(name.clone());
            clashing.insert(parent.to_owned());
        }
    }
    clashing
}

/// Puts together what facts have under one name.
fn current_file(files: &[FactFile]) -> Option<CurrentFile> {
    let first = files.first()?;
    let mut freshness = Freshness::default();
    let mut facts: Vec<RowPosition> = Vec::new();
    for file in files {
        freshness.job_may_run |= file.freshness.job_may_run;
        freshness.is_outdated_manual_entry |= file.freshness.is_outdated_manual_entry;
        // Two properties of a fact can have files with the same name.
        if facts.last() != Some(&file.fact) {
            facts.push(file.fact);
        }
    }
    let is_one_file = facts.len() == 1
        && files
            .iter()
            .all(|file| (&file.path, file.source) == (&first.path, first.source));
    Some(CurrentFile {
        path: first.path.clone(),
        paths: files.iter().map(|file| file.path.clone()).collect(),
        owners: files.iter().map(|file| file.owner).collect(),
        facts,
        freshness,
        source: is_one_file.then_some(first.source),
    })
}

impl FilesToPublish {
    fn read<D: Database>(
        &mut self,
        database: &mut D,
        schema: &Arc<Schema>,
        partition: PartitionId,
        properties: &[(KindId, PropertyId)],
        cancelled: &AtomicBool,
    ) -> Result<(), EngineError> {
        let mut kinds: Vec<KindId> = Vec::new();
        for &(kind, _) in properties {
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        let rules = schema.rules_for(kinds.clone())?;
        let place = Place { schema, partition };
        let unsettled = unsettled_jobs(database, place, &rules, None, cancelled)?;

        let mut names: BTreeMap<String, NameParts> = BTreeMap::new();
        for kind in kinds {
            check_cancelled(cancelled)?;
            let current = database
                .find_matches(partition, kind, &[], &[Vec::new()])?
                .pop()
                .ok_or_else(|| EngineError::internal("a search has no result"))?;
            let ids: Vec<FactId> = current.iter().map(|found| found.fact).collect();
            let facts = database.facts_by_id(partition, kind, &ids)?;
            check_count(&ids, facts.len())?;
            let outdated = if current.iter().any(|found| found.made_by.is_none()) {
                outdated_facts(database, schema, partition, kind, cancelled)?
            } else {
                HashSet::new()
            };
            for (row, found) in rows_of(&facts).zip(&current) {
                for &(_, property) in properties.iter().filter(|(of, _)| *of == kind) {
                    let value = value_of(row, property).map_err(EngineError::internal)?;
                    if value == Value::Missing {
                        continue;
                    }
                    let Value::File {
                        origin: FileOrigin::Written { by, index },
                        path,
                        meta,
                    } = value
                    else {
                        return Err(EngineError::internal("a rule output no written file"));
                    };
                    let name = names.entry(without_case(path.as_str())).or_default();
                    name.current.push(FactFile {
                        fact: RowPosition {
                            batch: self.facts.len(),
                            row: row.row,
                        },
                        owner: FileOwner {
                            fact: found.fact,
                            kind,
                            property,
                        },
                        path: path.to_buf(),
                        source: Source { by, index, meta },
                        freshness: Freshness {
                            job_may_run: found.made_by.is_some_and(|job| unsettled.contains(job)),
                            is_outdated_manual_entry: found.made_by.is_none()
                                && outdated.contains(&found.fact),
                        },
                    });
                }
            }
            self.facts.push((kind, facts));
        }
        for &(kind, property) in properties {
            for file in database.recorded_files(Some(partition), kind, property)? {
                let name = names.entry(without_case(file.path.as_str())).or_default();
                name.spellings.insert(file.path);
                name.recorded.push(file.meta);
                name.owners.insert(FileOwner {
                    fact: file.fact,
                    kind,
                    property,
                });
            }
        }

        let clashing = names_in_each_other(&names);
        self.names = names
            .into_iter()
            .map(|(key, parts)| {
                let mut current = current_file(&parts.current);
                if clashing.contains(&key)
                    && let Some(current) = &mut current
                {
                    current.source = None;
                }
                Name {
                    key,
                    current,
                    spellings: parts.spellings,
                    recorded: parts.recorded,
                    owners: parts.owners,
                }
            })
            .collect();
        Ok(())
    }

    /// Compares the files with those in the folder at `root`. Changes nothing.
    pub fn compare(
        self,
        root: &Path,
        options: PublishOptions,
        cancelled: &AtomicBool,
    ) -> Result<ComparedFiles, EngineError> {
        let mut disk = OutputDisk::new(root, &self.files_folder)?;
        let found = self
            .names
            .iter()
            .map(|name| name.look(&mut disk, options.hashing, cancelled))
            .collect::<Result<_, EngineError>>()?;
        Ok(ComparedFiles {
            files: self,
            found,
            disk,
            options,
        })
    }
}

impl Name {
    fn look(
        &self,
        disk: &mut OutputDisk,
        hashing: FileHashing,
        cancelled: &AtomicBool,
    ) -> Result<Vec<FoundFile>, EngineError> {
        let current = self.current.as_ref().map(|current| &current.path);
        let others = self.spellings.iter().filter(|path| Some(*path) != current);
        let paths: Vec<&RelativePathBuf> = current.into_iter().chain(others).collect();
        let has_several = paths.len() > 1;
        let mut files: Vec<FoundFile> = Vec::new();
        for path in paths {
            check_cancelled(cancelled)?;
            let looked = per_file(self.look_at(path, has_several, disk, hashing, cancelled))?;
            let file = looked.unwrap_or_else(|error| FoundFile::at(path, Found::Failed(error)));
            // Where case does not matter, two names can be the same file.
            let is_known =
                file.on_disk.is_some() && files.iter().any(|other| other.on_disk == file.on_disk);
            if !is_known {
                files.push(file);
            }
        }
        Ok(files)
    }

    fn look_at(
        &self,
        path: &RelativePathBuf,
        has_several: bool,
        disk: &mut OutputDisk,
        hashing: FileHashing,
        cancelled: &AtomicBool,
    ) -> Result<FoundFile, Stop> {
        let seen = match disk.look(path.as_path())? {
            Look::Seen(seen) => seen,
            Look::Blocked(obstacle) => {
                return Ok(FoundFile::at(path, Found::Blocked(obstacle)));
            }
        };
        if seen == Seen::Nothing {
            return Ok(FoundFile::at(path, Found::Nothing));
        }
        let on_disk = if has_several {
            disk.path_on_disk(path.as_path())?
        } else {
            path.as_str().to_owned()
        };
        let path = in_folder(parent_of(path.as_str()), name_of(&on_disk));
        let path = RelativePathBuf::new(path).map_err(EngineError::from)?;
        let content = disk.find_content(path.as_path(), seen, &self.recorded, hashing, cancelled);
        let found = match per_file(content)? {
            Ok(Some(hash)) => Found::Ours(seen, hash),
            Ok(None) => Found::Edited(seen),
            Err(error) => Found::Failed(error),
        };
        Ok(FoundFile {
            path,
            on_disk: Some(on_disk),
            found,
        })
    }
}

impl ComparedFiles {
    /// Makes the folder match, unless this is a dry run. A failure of one file does not stop the others.
    pub fn publish(
        mut self,
        elsewhere: &RecordedElsewhere,
        cancelled: &AtomicBool,
    ) -> Result<PublishResult, EngineError> {
        self.find_files_of_others(elsewhere, cancelled)?;
        let our_folders = self.our_folders();
        let mut planned = self.plan(&our_folders)?;
        self.check_sources(&mut planned, cancelled)?;
        self.keep_older_copies(&mut planned)?;
        if !self.options.dry_run {
            self.apply(&mut planned, &our_folders, cancelled)?;
        }
        Ok(PublishResult {
            files: planned.into_iter().map(|planned| planned.file).collect(),
            facts: self.files.facts,
        })
    }

    fn find_files_of_others(
        &mut self,
        elsewhere: &RecordedElsewhere,
        cancelled: &AtomicBool,
    ) -> Result<(), EngineError> {
        for (name, found) in self.files.names.iter().zip(&mut self.found) {
            let Some(recorded) = elsewhere.0.get(&name.key) else {
                continue;
            };
            for file in found {
                let Found::Edited(seen) = file.found else {
                    continue;
                };
                check_cancelled(cancelled)?;
                let content = per_file(self.disk.find_content(
                    file.path.as_path(),
                    seen,
                    recorded,
                    self.options.hashing,
                    cancelled,
                ))?;
                match content {
                    Ok(Some(_)) => file.found = Found::OfAnother,
                    Ok(None) => {}
                    Err(error) => file.found = Found::Failed(error),
                }
            }
        }
        Ok(())
    }

    /// Returns the folders that ever had files of ours. A folder comes after those in it.
    fn our_folders(&self) -> Vec<String> {
        let folders: BTreeSet<&str> = self
            .files
            .names
            .iter()
            .flat_map(|name| &name.spellings)
            .flat_map(|path| parents_of(path.as_str()))
            .collect();
        folders.into_iter().rev().map(ToOwned::to_owned).collect()
    }

    /// Decides what to do with each file. Changes nothing.
    fn plan(&mut self, our_folders: &[String]) -> Result<Vec<Planned>, EngineError> {
        // Those that are deleted can be in the way of others.
        let going: HashSet<String> = self
            .files
            .names
            .iter()
            .zip(&self.found)
            .flat_map(|(name, found)| {
                let kept = usize::from(name.source().is_some());
                found.iter().skip(kept)
            })
            .filter(|file| matches!(file.found, Found::Ours(..)))
            .map(|file| as_on_disk(file.path.as_str()))
            .collect();
        let our_folders = our_folders
            .iter()
            .map(|folder| as_on_disk(folder))
            .collect();

        let mut planned = Vec::new();
        for (name, found) in self.files.names.iter().zip(self.found.drain(..)) {
            let mut found = found.into_iter();
            let Some(current) = &name.current else {
                planned.extend(found.filter_map(plan_old_file));
                continue;
            };
            let Some(source) = current.source else {
                planned.extend(plan_collision(current, found));
                continue;
            };
            let mut first = found
                .next()
                .ok_or_else(|| EngineError::internal("a current file was not looked at"))?;
            if let Found::Blocked(obstacle) = &first.found {
                let path = current.path.as_path();
                let gives_way = match obstacle {
                    Obstacle::Folder => {
                        self.disk.will_be_empty(path.as_str(), &going, &our_folders)
                    }
                    Obstacle::ParentIsFile(parent) => Ok(going.contains(&as_on_disk(parent))),
                    Obstacle::ParentIsLink(_) => Ok(false),
                };
                first.found = match gives_way {
                    Ok(true) => Found::Nothing,
                    Ok(false) => Found::Failed(obstacle.to_error(&self.disk, path)),
                    Err(error) => Found::Failed(error),
                };
            }
            planned.extend(plan_current_file(
                current,
                source,
                first,
                found,
                self.options.edited_files,
            ));
        }
        Ok(planned)
    }

    /// Checks the files to copy before anything changes, so that older copies stay where one is lost.
    fn check_sources(
        &self,
        planned: &mut [Planned],
        cancelled: &AtomicBool,
    ) -> Result<(), EngineError> {
        let files_folder = &self.files.files_folder;
        // Without them, a file to delete could be the last copy.
        if planned.iter().any(Planned::has_changes) {
            files_folder.require_ours()?;
        }
        for planned in planned {
            let Step::Write { source, .. } = &planned.step else {
                continue;
            };
            check_cancelled(cancelled)?;
            let source = source.file(files_folder, &planned.file.path);
            if let Err(error) = per_file(source.check(self.options.hashing, cancelled))? {
                planned.fail(error);
            }
        }
        Ok(())
    }

    /// Leaves out the files to delete whose fact failed to get its new one, so that the older copy stays.
    /// Those that others need out of their way still go.
    fn keep_older_copies(&self, planned: &mut Vec<Planned>) -> Result<(), EngineError> {
        let mut failed: HashSet<FileOwner> = HashSet::new();
        for planned in &*planned {
            if planned.file.status == PublishStatus::Failed && !planned.file.facts.is_empty() {
                let current = self.name(&planned.file.path)?.current.as_ref();
                failed.extend(current.iter().flat_map(|current| &current.owners));
            }
        }
        if failed.is_empty() {
            return Ok(());
        }
        let written = WrittenPaths::of(planned);
        let mut kept = HashSet::new();
        for planned in &*planned {
            let path = &planned.file.path;
            if planned.is_deletion()
                && !written.need_gone(path)
                && !self.name(path)?.owners.is_disjoint(&failed)
            {
                kept.insert(path.clone());
            }
        }
        planned.retain(|planned| !kept.contains(&planned.file.path));
        Ok(())
    }

    fn name(&self, path: &RelativePathBuf) -> Result<&Name, EngineError> {
        let key = without_case(path.as_str());
        // They are in the order of their keys.
        self.files
            .names
            .binary_search_by(|name| name.key.cmp(&key))
            .ok()
            .and_then(|index| self.files.names.get(index))
            .ok_or_else(|| EngineError::internal("a planned file has an unknown name"))
    }

    fn apply(
        &mut self,
        planned: &mut Vec<Planned>,
        our_folders: &[String],
        cancelled: &AtomicBool,
    ) -> Result<(), EngineError> {
        self.disk.create()?;
        let mut folders: BTreeSet<&str> = our_folders.iter().map(String::as_str).collect();
        folders.insert("");
        folders.extend(
            planned
                .iter()
                .map(|planned| parent_of(planned.file.path.as_str())),
        );
        for folder in folders {
            self.disk.delete_unfinished(folder);
        }

        let written = WrittenPaths::of(planned);
        for planned in planned.iter_mut() {
            let is_early = !planned.is_deletion() || written.need_gone(&planned.file.path);
            if is_early && !matches!(planned.step, Step::Write { .. }) {
                check_cancelled(cancelled)?;
                planned.delete_files(&self.disk);
            }
        }
        // A file can now have the name of a folder. The others may get files again. They keep what the
        // user set for them, such as who may read them.
        self.disk.delete_empty_folders(
            our_folders
                .iter()
                .filter(|folder| written.have_file_at_or_above(&as_on_disk(folder))),
        );
        let mut left_behind = Vec::new();
        for (index, planned) in planned.iter_mut().enumerate() {
            check_cancelled(cancelled)?;
            let done = planned.take_step(&mut self.disk, &self.files.files_folder, cancelled);
            if let Err(error) = per_file(done)? {
                planned.fail(error);
            } else if matches!(planned.step, Step::Write { .. }) {
                left_behind.extend(
                    planned
                        .delete_old_names(&self.disk)
                        .into_iter()
                        .map(|file| (index, file)),
                );
            }
        }
        // The last one first, so that the other positions stay right.
        for (index, file) in left_behind.into_iter().rev() {
            planned.insert(index.saturating_add(1), file);
        }
        self.keep_older_copies(planned)?;
        for planned in planned.iter_mut().filter(|planned| planned.is_deletion()) {
            check_cancelled(cancelled)?;
            planned.delete_files(&self.disk);
        }
        self.disk.delete_empty_folders(our_folders);
        Ok(())
    }
}

/// The paths of files to write, as [`as_on_disk`] returns them.
struct WrittenPaths {
    files: HashSet<String>,
    folders: HashSet<String>,
}

impl WrittenPaths {
    fn of(planned: &[Planned]) -> Self {
        let files: HashSet<String> = planned
            .iter()
            .filter(|planned| matches!(planned.step, Step::Write { .. }))
            .map(|planned| as_on_disk(planned.file.path.as_str()))
            .collect();
        let folders = files
            .iter()
            .flat_map(|file| parents_of(file))
            .map(ToOwned::to_owned)
            .collect();
        Self { files, folders }
    }

    fn have_file_at_or_above(&self, path: &str) -> bool {
        self.files.contains(path) || parents_of(path).any(|parent| self.files.contains(parent))
    }

    /// Whether the file at `path` must be gone before the others are written.
    fn need_gone(&self, path: &RelativePathBuf) -> bool {
        let path = as_on_disk(path.as_str());
        self.folders.contains(&path) || self.have_file_at_or_above(&path)
    }
}

impl Name {
    fn source(&self) -> Option<Source> {
        self.current.as_ref()?.source
    }
}

impl Source {
    fn file<'a>(&self, files_folder: &'a FilesFolder, path: &'a RelativePathBuf) -> SourceFile<'a> {
        SourceFile {
            files_folder,
            by: self.by,
            index: self.index,
            path: path.as_path(),
            meta: self.meta,
        }
    }
}

impl Planned {
    fn without_facts(path: RelativePathBuf, status: PublishStatus) -> Self {
        Self {
            file: PublishedFile {
                path,
                status,
                freshness: Freshness::default(),
                facts: Vec::new(),
                error: None,
            },
            step: Step::Nothing,
            delete: Vec::new(),
        }
    }

    fn of_current(current: &CurrentFile, status: PublishStatus) -> Self {
        let mut planned = Self::without_facts(current.path.clone(), status);
        planned.file.freshness = current.freshness;
        planned.file.facts.clone_from(&current.facts);
        planned
    }

    fn failed(path: RelativePathBuf, error: PublishError) -> Self {
        let mut planned = Self::without_facts(path, PublishStatus::Failed);
        planned.file.error = Some(error);
        planned
    }

    fn fail(&mut self, error: PublishError) {
        self.file.status = PublishStatus::Failed;
        self.file.error = Some(error);
        self.step = Step::Nothing;
        self.delete.clear();
    }

    /// Whether it is a file that no current fact has and that is still to be deleted.
    fn is_deletion(&self) -> bool {
        self.file.status == PublishStatus::Deleted && !self.delete.is_empty()
    }

    fn has_changes(&self) -> bool {
        !matches!(self.step, Step::Nothing) || !self.delete.is_empty()
    }

    fn delete_files(&mut self, disk: &OutputDisk) {
        for (path, seen) in std::mem::take(&mut self.delete) {
            if let Err(error) = disk.delete_file(path.as_path(), seen) {
                // Names that collide still do.
                if self.file.status == PublishStatus::Deleted {
                    self.file.status = PublishStatus::Failed;
                }
                self.file.error = Some(error);
            }
        }
    }

    /// Deletes the file under its old names once it has the new one. Returns those that are still there.
    fn delete_old_names(&mut self, disk: &OutputDisk) -> Vec<Self> {
        std::mem::take(&mut self.delete)
            .into_iter()
            .filter_map(|(path, seen)| {
                let error = disk.delete_file(path.as_path(), seen).err()?;
                Some(Self::failed(path, error))
            })
            .collect()
    }

    fn take_step(
        &self,
        disk: &mut OutputDisk,
        files_folder: &FilesFolder,
        cancelled: &AtomicBool,
    ) -> Result<(), Stop> {
        let path = self.file.path.as_path();
        match &self.step {
            Step::Nothing => {}
            Step::SetTime(seen, meta) => disk.set_time(path, *seen, meta.modified_at),
            Step::Rename { from, seen } => disk.rename(from.as_path(), path, *seen)?,
            Step::Write {
                source,
                seen,
                rename_from,
            } => {
                if let Some(from) = rename_from {
                    disk.rename(from.as_path(), path, *seen)?;
                }
                disk.write(
                    &source.file(files_folder, &self.file.path),
                    *seen,
                    cancelled,
                )?;
            }
        }
        Ok(())
    }
}

/// Decides about a file that no current fact has.
fn plan_old_file(file: FoundFile) -> Option<Planned> {
    match file.found {
        Found::Nothing | Found::OfAnother | Found::Blocked(_) => None,
        Found::Ours(seen, _) => {
            let mut planned = Planned::without_facts(file.path.clone(), PublishStatus::Deleted);
            planned.delete.push((file.path, seen));
            Some(planned)
        }
        Found::Edited(_) => Some(Planned::without_facts(file.path, PublishStatus::Edited)),
        Found::Failed(error) => Some(Planned::failed(file.path, error)),
    }
}

/// Decides about a name that several facts have. An unedited file could be of any of them.
fn plan_collision(current: &CurrentFile, found: impl Iterator<Item = FoundFile>) -> Vec<Planned> {
    let mut collision = Planned::of_current(current, PublishStatus::NameCollision);
    let mut others = Vec::new();
    for (index, file) in found.enumerate() {
        // The first one is at the path of the current file, however the disk spells it.
        let has_name = index == 0 || current.paths.contains(&file.path);
        match file.found {
            Found::Ours(seen, _) => collision.delete.push((file.path, seen)),
            Found::Failed(error) if has_name => collision.file.error = Some(error),
            Found::Nothing
            | Found::Edited(_)
            | Found::OfAnother
            | Found::Blocked(_)
            | Found::Failed(_) => {
                if !has_name {
                    others.extend(plan_old_file(file));
                }
            }
        }
    }
    others.insert(0, collision);
    others
}

/// Decides about a file that one current fact has. `first` is what is at its name, and `old` at names
/// that differ in case.
fn plan_current_file(
    current: &CurrentFile,
    source: Source,
    first: FoundFile,
    old: impl Iterator<Item = FoundFile>,
    edited_files: EditedFiles,
) -> Vec<Planned> {
    let rename_from = (first.path != current.path).then_some(first.path);
    let write = |status, seen, rename_from| {
        let mut planned = Planned::of_current(current, status);
        planned.step = Step::Write {
            source,
            seen,
            rename_from,
        };
        planned
    };
    let mut planned = match first.found {
        Found::Nothing => write(PublishStatus::Added, Seen::Nothing, None),
        Found::Ours(seen, hash) if hash == source.meta.hash => {
            let mut planned = Planned::of_current(current, PublishStatus::Unchanged);
            if let Some(from) = rename_from {
                planned.file.status = PublishStatus::Replaced;
                planned.step = Step::Rename { from, seen };
            } else if !seen.has_time_of(&source.meta) {
                planned.step = Step::SetTime(seen, source.meta);
            }
            planned
        }
        Found::Ours(seen, _) => write(PublishStatus::Replaced, seen, rename_from),
        Found::Edited(seen) => match edited_files {
            EditedFiles::Keep => Planned::of_current(current, PublishStatus::Edited),
            EditedFiles::Overwrite => write(PublishStatus::Overwritten, seen, rename_from),
        },
        Found::OfAnother => Planned::of_current(current, PublishStatus::NameCollision),
        Found::Blocked(_) | Found::Failed(_) => {
            let mut planned = Planned::of_current(current, PublishStatus::Failed);
            if let Found::Failed(error) = first.found {
                planned.file.error = Some(error);
            }
            planned
        }
    };
    let mut others = Vec::new();
    for file in old {
        match (&file.found, &planned.step) {
            // It only gets another name.
            (Found::Ours(seen, _), Step::Write { .. }) => {
                planned.delete.push((file.path, *seen));
                if planned.file.status == PublishStatus::Added {
                    planned.file.status = PublishStatus::Replaced;
                }
            }
            // The older copy stays until the new one can be there.
            (Found::Ours(..), _) if planned.file.status == PublishStatus::Failed => {}
            _ => others.extend(plan_old_file(file)),
        }
    }
    others.insert(0, planned);
    others
}

//! Storage trait and database record types.

use std::error::Error;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use crate::batch::{BatchRow, FactBatch};
use crate::lookup::Comparison;
use crate::relative_path::{RelativePath, RelativePathBuf};
use crate::rules::{ImplementationVersion, InputId, RuleId};
use crate::runs::{
    AnchorId, AttemptEnding, AttemptId, JobId, Observation, RunEnding, RunId, StoredJob,
    StoredMatch, StoredRun,
};
use crate::schema::{
    FactId, Kind, KindId, PartitionId, Property, PropertyId, PropertyRole, SaveNumber, Schema,
    VersionId,
};
use crate::value::{FileMeta, FileOrigin, FileWriterId, Fingerprint, Timestamp};

/// A stored property value returned by the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredValue {
    Fingerprint(Fingerprint),
    File(StoredFile),
}

/// A stored value of a file property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFile {
    pub origin: StoredFileOrigin,
    pub path: RelativePathBuf,
    pub meta: FileMeta,
}

/// A [`FileOrigin`] that owns its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredFileOrigin {
    InputFolder(String),
    Written { by: FileWriterId, index: u32 },
}

impl StoredFile {
    /// Copies the parts of a [`Value::File`].
    #[must_use]
    pub fn new(origin: FileOrigin<'_>, path: RelativePath<'_>, meta: FileMeta) -> Self {
        Self {
            origin: match origin {
                FileOrigin::InputFolder(name) => StoredFileOrigin::InputFolder(name.to_owned()),
                FileOrigin::Written { by, index } => StoredFileOrigin::Written { by, index },
            },
            path: path.to_buf(),
            meta,
        }
    }

    #[must_use]
    pub fn origin(&self) -> FileOrigin<'_> {
        match &self.origin {
            StoredFileOrigin::InputFolder(name) => FileOrigin::InputFolder(name),
            &StoredFileOrigin::Written { by, index } => FileOrigin::Written { by, index },
        }
    }
}

/// The id of the files of a database, which their folder has too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilesId(pub [u8; 16]);

impl fmt::Display for FilesId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// What a database knows about the folder of its files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilesState {
    pub id: FilesId,
    /// Whether the folder was created. If it is missing then, files are lost.
    pub in_use: bool,
}

/// A written file that a version of a fact had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedFile {
    pub fact: FactId,
    pub path: RelativePathBuf,
    pub meta: FileMeta,
}

/// Where a file is recorded.
#[derive(Debug, Clone, Copy)]
pub struct FilePlace<'a> {
    pub kind: KindId,
    pub property: PropertyId,
    pub origin: FileOrigin<'a>,
    pub path: RelativePath<'a>,
}

/// The current content of a stored fact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredContent {
    Retracted,
    Present(Vec<Option<StoredValue>>),
}

/// A fact read back from storage for comparison during save.
#[derive(Debug)]
pub struct StoredFact {
    pub fact: FactId,
    pub key: Vec<Fingerprint>,
    /// The current version by the asked maker, or `None` if it has none.
    pub version: Option<StoredVersion>,
}

/// The current version of a fact by one maker: a job, or the host.
#[derive(Debug)]
pub struct StoredVersion {
    pub content: StoredContent,
    pub made_by: Option<JobId>,
    pub joined: SaveNumber,
    /// If the user entered it: the version that the jobs output then, or `None` if there was none.
    pub jobs_version: Option<VersionId>,
}

/// The content of a new version to insert.
#[derive(Debug)]
pub enum VersionContent<'a> {
    Values(BatchRow<'a>),
    /// With a row that has the key, if there is one.
    Retraction(Option<BatchRow<'a>>),
}

/// The job that output a version, and the attempt that it did so in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MadeBy {
    pub job: JobId,
    pub attempt: AttemptId,
}

/// A single version record to write to storage. It becomes the current one of its fact and maker.
#[derive(Debug)]
pub struct NewVersion<'a> {
    pub version: VersionId,
    /// Has the same number as `version` if this is the first version of the fact.
    pub fact: FactId,
    pub key: Vec<Fingerprint>,
    pub content: VersionContent<'a>,
    pub note: &'a str,
    pub recorded_at: Timestamp,
    /// `None` if the host recorded it, or the user entered it.
    pub made_by: Option<MadeBy>,
    pub joined: SaveNumber,
    /// If the user entered it: the version that the jobs output now, or `None` if there is none.
    pub jobs_version: Option<VersionId>,
}

/// A rerun request to save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewRerunRequest<'a> {
    pub job: JobId,
    /// The latest attempt of the job.
    pub after: Option<AttemptId>,
    pub note: &'a str,
    pub requested_at: Timestamp,
}

/// A manual entry that was not withdrawn, returned by [`Database::manual_entries`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredManualEntry {
    pub fact: FactId,
    pub is_retraction: bool,
    pub note: String,
    pub entered_at: Timestamp,
    /// The version that the jobs output when it was entered.
    pub jobs_version: Option<VersionId>,
}

/// One page of manual entries.
#[derive(Debug)]
pub struct ManualEntryPage {
    pub entries: Vec<StoredManualEntry>,
    /// One row for each entry. It has only the key if the entry is a retraction.
    pub facts: FactBatch,
    pub next_after: Option<FactId>,
}

/// A job's version of a fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredCandidate {
    pub job: JobId,
    pub version: VersionId,
}

/// A fact that several jobs output, returned by [`Database::collisions`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCollision {
    /// At least two: the holder, and then the others in the order in which they would take over.
    pub candidates: Vec<StoredCandidate>,
    pub has_manual_entry: bool,
}

/// One page of collisions.
#[derive(Debug)]
pub struct StoredCollisionPage {
    pub collisions: Vec<StoredCollision>,
    pub next_after: Option<FactId>,
}

/// An attempt to save before its job runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAttempt {
    pub attempt: AttemptId,
    pub anchor: AnchorId,
    /// What the job reads for its anchor and for each lookup that was searched, in the order of the
    /// inputs.
    pub observed: Vec<Observation>,
    /// What the lookups in `observed` searched for.
    pub searches: Vec<Search>,
}

/// What an attempt searched for in a lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    pub input: InputId,
    /// One for each condition of the lookup, without those of its matches: these compare with the facts
    /// that `observed` has for the earlier sets. `None` is null, or a property of an earlier fact that
    /// does not exist, for which `observed` has nothing.
    pub values: Vec<Option<Fingerprint>>,
}

/// The attempts of one chunk.
#[derive(Debug, Clone, Copy)]
pub struct NewAttempts<'a> {
    pub run: RunId,
    pub rule: RuleId,
    pub implementation_version: ImplementationVersion,
    pub started_at: Timestamp,
    pub attempts: &'a [NewAttempt],
}

/// A filter over properties of a fact kind when reading a page.
#[derive(Debug, Clone)]
pub enum Filter {
    /// `None` is null.
    Equals(PropertyId, Option<Fingerprint>),
    Not(Box<Filter>),
    And(Box<Filter>, Box<Filter>),
    Or(Box<Filter>, Box<Filter>),
}

impl Filter {
    /// Returns a property that the filter uses and that is not part of the key, if there is one.
    #[must_use]
    pub fn property_outside_key<'a>(&self, kind: &'a Kind) -> Option<&'a Property> {
        match self {
            Self::Equals(id, _) => kind
                .property(*id)
                .filter(|property| property.role != PropertyRole::Key),
            Self::Not(filter) => filter.property_outside_key(kind),
            Self::And(left, right) | Self::Or(left, right) => left
                .property_outside_key(kind)
                .or_else(|| right.property_outside_key(kind)),
        }
    }
}

/// Which page of a list to read.
#[derive(Debug, Clone)]
pub struct PageRequest<'a, C> {
    /// What the page before it ended with, or `None` for the first page.
    pub after: Option<C>,
    /// Must be greater than zero.
    pub max_rows: u32,
    pub cancelled: &'a AtomicBool,
}

/// Which jobs of a rule to read.
#[derive(Debug, Clone, Copy)]
pub enum WhichJobs<'a> {
    All,
    /// Those of these anchors that exist.
    Of(&'a [AnchorId]),
    /// Those whose anchor facts match a filter that has only key properties.
    Matching(&'a Filter),
}

/// Which attempts to read.
#[derive(Debug, Clone, Copy)]
pub enum AttemptsOf<'a> {
    Rule {
        rule: RuleId,
        /// Can only use the key of the anchor fact.
        filter: Option<&'a Filter>,
    },
    Run(RunId),
}

/// One page of runs, the newest first.
#[derive(Debug)]
pub struct RunPage {
    pub runs: Vec<StoredRun>,
    pub next_after: Option<RunId>,
}

/// An attempt returned by [`Database::attempts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptEntry {
    pub attempt: AttemptId,
    pub run: RunId,
    pub job: JobId,
    pub implementation_version: ImplementationVersion,
    pub started_at: Timestamp,
    /// `None` while it runs, or if nobody knows when it was interrupted.
    pub ended_at: Option<Timestamp>,
    /// `None` while it runs.
    pub ending: Option<AttemptEnding>,
}

/// One page of attempts, the newest first.
#[derive(Debug)]
pub struct AttemptEntryPage {
    pub attempts: Vec<AttemptEntry>,
    pub next_after: Option<AttemptId>,
}

/// What was saved about a job when one of its attempts started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BeforeAttempt {
    pub latest_attempt: Option<PreviousAttempt>,
    /// Whether the user had asked for the job to run again.
    pub is_rerun_requested: bool,
}

/// The attempt of a job before another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviousAttempt {
    pub attempt: AttemptId,
    pub implementation_version: ImplementationVersion,
    pub is_accepted: bool,
}

/// One page of current facts returned by [`Database::current_page`].
#[derive(Debug)]
pub struct Page {
    pub facts: FactBatch,
    pub next_after: Option<FactId>,
}

/// Controls whether opening a partition requires it to exist, be new, or either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartitionMode {
    Open,
    Create,
    OpenOrCreate,
}

/// An error returned by a [`Database`] implementation.
#[derive(Debug)]
pub enum DatabaseError {
    Busy,
    /// The database reported an error with its own `code`, or refused the options or the
    /// declarations with code 0.
    Failed {
        code: i32,
        message: String,
    },
    Damaged {
        what: String,
    },
    Cancelled,
    /// A bug in the engine.
    Internal(String),
}

impl fmt::Display for DatabaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => f.write_str("database is busy"),
            Self::Failed { code, message } => write!(f, "database failed ({code}): {message}"),
            Self::Damaged { what } => write!(f, "database is damaged: {what}"),
            Self::Cancelled => f.write_str("operation was cancelled"),
            Self::Internal(message) => write!(f, "internal error: {message}"),
        }
    }
}

impl Error for DatabaseError {}

/// Storage backend used by [`crate::Engine`].
///
/// A key has the fingerprint of each key property, in the order of the saved schema.
///
/// Each maker of a fact, which is a job or the host, has at most one current version of it. The
/// version of a job is live if it is not retracted and the job is not orphaned: a rule still outputs
/// the kind, and the job's anchor fact is current too.
///
/// One version of a fact counts. For an input fact, it is the only current one. For a derived fact,
/// it is the user's manual entry, or else the live version with the smallest place, which is the
/// larger of [`NewVersion::joined`] and the place of the job's anchor fact. The place of a fact is the
/// smallest of its live versions and manual entry. Of several with the same place, that of the first
/// declared rule counts, and then the one with the smallest key of the anchor fact.
///
/// A fact is current if the version that counts exists and is not retracted. All of this is worked out
/// on every read.
pub trait Database {
    /// Returns the folder for the engine's own files. It must be the same for everyone who uses this
    /// data, and on a local disk. Returns `None` if nobody else can use
    /// this data, and it is gone when this engine closes.
    fn engine_folder(&self) -> Option<PathBuf>;
    fn begin(&mut self) -> Result<(), DatabaseError>;
    /// Begins a transaction that only reads. Everything it reads is from the same moment, and others
    /// can write meanwhile.
    fn begin_read(&mut self) -> Result<(), DatabaseError>;
    fn commit(&mut self) -> Result<(), DatabaseError>;
    fn roll_back(&mut self) -> Result<(), DatabaseError>;
    fn read_schema(&mut self) -> Result<Option<Schema>, DatabaseError>;
    fn create_tables(&mut self, schema: &Schema) -> Result<(), DatabaseError>;
    /// Returns the id of the files, which [`Self::create_tables`] chose at random.
    fn files_state(&mut self) -> Result<FilesState, DatabaseError>;
    /// Chooses another id, which no folder has yet.
    fn renew_files_id(&mut self) -> Result<(), DatabaseError>;
    /// Remembers that the folder with the current id exists.
    fn set_files_in_use(&mut self) -> Result<(), DatabaseError>;
    fn find_partition(&mut self, key: &[Fingerprint])
    -> Result<Option<PartitionId>, DatabaseError>;
    fn insert_partition(
        &mut self,
        id: PartitionId,
        key: &[Fingerprint],
    ) -> Result<(), DatabaseError>;
    fn take_ids(&mut self, count: u32) -> Result<i64, DatabaseError>;
    fn take_save_number(&mut self) -> Result<SaveNumber, DatabaseError>;
    /// Returns the fact with each of these keys, even if it is not current.
    fn find_facts(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        keys: &[&[Fingerprint]],
    ) -> Result<Vec<Option<FactId>>, DatabaseError>;
    /// Returns the fact with each of these keys, with the version that the host recorded or the user
    /// entered.
    fn facts_by_key(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        keys: &[&[Fingerprint]],
    ) -> Result<Vec<Option<StoredFact>>, DatabaseError>;
    /// Returns all facts of a kind that the host records.
    fn facts_of_kind(
        &mut self,
        partition: PartitionId,
        kind: KindId,
    ) -> Result<Vec<StoredFact>, DatabaseError>;
    /// Returns the current versions of `kind` that one of these jobs of `rule` output and that are not
    /// retracted.
    fn facts_output_by(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        rule: RuleId,
        anchors: &[AnchorId],
    ) -> Result<Vec<StoredFact>, DatabaseError>;
    fn insert_versions(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        versions: &[NewVersion<'_>],
    ) -> Result<(), DatabaseError>;
    /// Marks the manual entries of these facts as no longer current.
    fn withdraw_manual_entries(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        facts: &[FactId],
    ) -> Result<(), DatabaseError>;
    fn insert_rerun_requests(
        &mut self,
        requests: &[NewRerunRequest<'_>],
    ) -> Result<(), DatabaseError>;
    /// Returns for each of these facts the version that counts among those of its jobs, whether or not
    /// the user entered one.
    fn jobs_versions(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        facts: &[FactId],
    ) -> Result<Vec<Option<VersionId>>, DatabaseError>;
    /// Returns the keys of these facts, in the same order. The facts need not be current.
    fn keys(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        facts: &[FactId],
    ) -> Result<FactBatch, DatabaseError>;
    /// Returns the job that output each of these versions, in the same order. It is `None` if the host
    /// recorded the version or the user entered it.
    fn makers(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        versions: &[VersionId],
    ) -> Result<Vec<Option<MadeBy>>, DatabaseError>;
    /// Returns the facts of these versions, in the same order. They need not be current, but must have
    /// content.
    fn versions(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        versions: &[VersionId],
    ) -> Result<FactBatch, DatabaseError>;
    /// Returns the manual entries of `kind` in the order of their facts. A filter on a property outside
    /// the key matches only entries with content.
    fn manual_entries(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<ManualEntryPage, DatabaseError>;
    /// Returns the facts of `kind` that have several live versions. `filter` has only key properties.
    fn collisions(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<StoredCollisionPage, DatabaseError>;
    fn current_page(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<Page, DatabaseError>;
    /// Returns the current facts with these ids, in the same order. Each must have one.
    fn facts_by_id(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        facts: &[FactId],
    ) -> Result<FactBatch, DatabaseError>;
    /// Returns the fingerprints of `properties` in the current version of each of these facts, in the
    /// same order. A missing value has none. All of the facts are current.
    fn fingerprints(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        properties: &[PropertyId],
        facts: &[FactId],
    ) -> Result<Vec<Vec<Option<Fingerprint>>>, DatabaseError>;
    /// Returns for each of `searches` the current facts of `kind` that meet all of `conditions`, in the
    /// order of their ids. A search has one value for each condition, and `None` is null, which equals
    /// only null. A property can be given twice.
    fn find_matches(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        conditions: &[(PropertyId, Comparison)],
        searches: &[Vec<Option<Fingerprint>>],
    ) -> Result<Vec<Vec<StoredMatch>>, DatabaseError>;

    /// Returns the current facts whose file was recorded at `place`.
    fn facts_with_file(
        &mut self,
        partition: PartitionId,
        place: &FilePlace<'_>,
    ) -> Result<FactBatch, DatabaseError>;

    /// Returns the path of the file that each current fact of `kind` has in `property`, if it has one,
    /// in the order of the ids of the facts.
    fn current_file_paths(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        property: PropertyId,
    ) -> Result<Vec<(FactId, RelativePathBuf)>, DatabaseError>;

    /// Changes the time of the file at `place`, and whether to hash it again, in every current version
    /// that has it with the same size and hash.
    fn update_file(
        &mut self,
        partition: PartitionId,
        place: &FilePlace<'_>,
        meta: &FileMeta,
    ) -> Result<(), DatabaseError>;
    /// Returns every written file that a version of `kind` ever had in `property`, each only once for
    /// the same fact. They are from every partition if `partition` is `None`.
    fn recorded_files(
        &mut self,
        partition: Option<PartitionId>,
        kind: KindId,
        property: PropertyId,
    ) -> Result<Vec<RecordedFile>, DatabaseError>;
    /// Returns every file that was written and that a current version of any partition has, by what
    /// wrote it and its index. A file can be in the result more than once.
    fn written_files(&mut self) -> Result<Vec<(FileWriterId, u32)>, DatabaseError>;

    fn insert_run(
        &mut self,
        run: RunId,
        partition: PartitionId,
        started_at: Timestamp,
    ) -> Result<(), DatabaseError>;
    /// `ended_at` is `None` if nobody knows it.
    fn end_run(
        &mut self,
        run: RunId,
        ending: RunEnding,
        ended_at: Option<Timestamp>,
    ) -> Result<(), DatabaseError>;
    /// Returns runs of `partition`, the newest first.
    fn runs(
        &mut self,
        partition: PartitionId,
        page: &PageRequest<'_, RunId>,
    ) -> Result<RunPage, DatabaseError>;
    fn find_run(&mut self, run: RunId) -> Result<Option<StoredRun>, DatabaseError>;
    /// Returns the run of `partition` that has not ended, if there is one.
    fn find_open_run(&mut self, partition: PartitionId) -> Result<Option<RunId>, DatabaseError>;
    /// Returns the runs of all partitions that have not ended.
    fn open_runs(&mut self) -> Result<Vec<(PartitionId, RunId)>, DatabaseError>;

    /// Returns jobs of `rule` in the order of their anchors, or in that of [`WhichJobs::Of`]. Orphaned
    /// jobs are left out.
    fn jobs(
        &mut self,
        partition: PartitionId,
        rule: RuleId,
        which: WhichJobs<'_>,
    ) -> Result<Vec<StoredJob>, DatabaseError>;
    /// Returns attempts in `partition`, the newest first, also of jobs that are orphaned now.
    fn attempts(
        &mut self,
        partition: PartitionId,
        of: AttemptsOf<'_>,
        page: &PageRequest<'_, AttemptId>,
    ) -> Result<AttemptEntryPage, DatabaseError>;
    /// Returns what each of these attempts of `rule` read.
    fn observations(
        &mut self,
        rule: RuleId,
        attempts: &[AttemptId],
    ) -> Result<Vec<Vec<Observation>>, DatabaseError>;
    /// Returns what was saved about the job of each of these attempts when it started.
    fn before_attempts(
        &mut self,
        attempts: &[AttemptId],
    ) -> Result<Vec<BeforeAttempt>, DatabaseError>;
    fn insert_attempts(&mut self, attempts: &NewAttempts<'_>) -> Result<(), DatabaseError>;
    /// Returns the attempts of `run` that have not ended.
    fn open_attempts(&mut self, run: RunId) -> Result<Vec<AttemptId>, DatabaseError>;
    /// Returns the attempts of the last run of `partition` that were cancelled or interrupted.
    fn stopped_attempts(&mut self, partition: PartitionId)
    -> Result<Vec<AttemptId>, DatabaseError>;
    /// Returns the job of each of these attempts, in the same order.
    fn jobs_of_attempts(&mut self, attempts: &[AttemptId]) -> Result<Vec<JobId>, DatabaseError>;
    /// `ended_at` is `None` if nobody knows it.
    fn end_attempts(
        &mut self,
        attempts: &[(AttemptId, AttemptEnding)],
        ended_at: Option<Timestamp>,
    ) -> Result<(), DatabaseError>;
}

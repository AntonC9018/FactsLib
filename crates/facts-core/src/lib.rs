//! All decisions of the engine: staleness, orphans, picks and collisions.

#![forbid(unsafe_code)]

mod batch;
mod blocking;
mod changes;
mod chunk;
mod chunk_plan;
mod closures;
mod collisions;
mod database;
mod engine;
mod error;
mod file_checks;
mod files;
mod history;
mod input_changes;
mod job_queries;
mod lineage;
mod lookup;
mod manual_entries;
mod matching;
mod opening;
mod projection;
mod publishing;
mod reading;
mod relative_path;
mod rows;
mod rules;
mod run_lock;
mod running;
mod runs;
mod save_plan;
mod schema;
mod schema_difference;
mod searching;
mod validation;
mod value;
mod version_writer;
mod written_files;

pub use batch::{BatchRow, FactBatch, RowKind, ValueError};
pub use blocking::BlockingJobs;
pub use changes::{ChangeCounts, ChangeSet};
pub use chunk::{Chunk, Job};
pub use closures::{Closure, Direction};
pub use collisions::{Collision, CollisionPage};
pub use database::{
    AttemptEntry, AttemptEntryPage, AttemptsOf, BeforeAttempt, Database, DatabaseError, FilePlace,
    FilesId, FilesState, Filter, MadeBy, ManualEntryPage, NewAttempt, NewAttempts, NewRerunRequest,
    NewVersion, Page, PageRequest, PartitionMode, PreviousAttempt, RecordedFile, RunPage, Search,
    StoredCandidate, StoredCollision, StoredCollisionPage, StoredContent, StoredFact, StoredFile,
    StoredFileOrigin, StoredManualEntry, StoredValue, StoredVersion, VersionContent, WhichJobs,
};
pub use engine::Engine;
pub use error::EngineError;
pub use file_checks::{
    ChangedFile, ChangedFiles, CheckedFiles, FileCheck, FileProblem, RecordedFiles,
};
pub use files::{
    CompletedFile, DeletedFiles, FileHashing, FileWriter, FilesFolder, InputFile, InputFolders,
    NotDeletedFile, OutputFolders, PartitionFolders, PublishError, PublishLock, WrittenFiles,
};
pub use history::{AttemptPage, AttemptQuery, AttemptRecord};
pub use input_changes::InputChange;
pub use job_queries::{Detail, JobCursor, JobPage, JobQuery, JobStatus, MissingInput};
pub use lineage::{Lineage, LineageFact, LineageJob, LineageRead};
pub use lookup::{
    Comparison, Condition, Lookup, Match, MatchBlocks, MatchCondition, NullCheck, Pick, PickOrder,
    SearchedValue, SetLookup,
};
pub use manual_entries::{OutdatedManualEntry, OutdatedManualEntryPage};
pub use opening::Need;
pub use projection::{Projection, hash_projection};
pub use publishing::{
    ComparedFiles, EditedFiles, FilesToPublish, Freshness, PublishOptions, PublishResult,
    PublishStatus, PublishedFile, RecordedElsewhere,
};
pub use relative_path::{RelativePath, RelativePathBuf};
pub use rows::{JobReference, RowPosition};
pub use rules::{
    Cardinality, ImplementationVersion, Input, InputId, InputRole, Output, Rule, RuleId,
};
pub use running::{Frontier, FrontierOptions};
pub use runs::{
    AnchorId, AttemptEnding, AttemptFailure, AttemptId, ChunkCounts, FailedJobs, FailureKind,
    JobCounts, JobId, JobStates, Observation, Observed, RerunRequest, RunEnding, RunId,
    StaleReasons, StoredAttempt, StoredJob, StoredMatch, StoredRun,
};
pub use schema::{
    DeclarationError, FactId, FolderId, Keep, Kind, KindId, OutputFolder, OutputFolderId,
    PartitionId, Property, PropertyId, PropertyRole, PropertyType, SaveNumber, Schema, VersionId,
    properties_with_ids,
};
pub use value::{
    ChangeSetId, FileMeta, FileOrigin, FileWriterId, Fingerprint, Hash, Hasher, Timestamp, Value,
};
pub use written_files::UnusedFiles;

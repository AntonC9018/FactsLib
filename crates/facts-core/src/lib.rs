//! All decisions of the engine: staleness, orphans, picks and collisions.

#![forbid(unsafe_code)]

mod batch;
mod changes;
mod chunk;
mod chunk_plan;
mod collisions;
mod database;
mod engine;
mod error;
mod file_checks;
mod files;
mod lookup;
mod manual_entries;
mod matching;
mod opening;
mod projection;
mod publishing;
mod reading;
mod relative_path;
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
pub use changes::{ChangeCounts, ChangeSet};
pub use chunk::{Chunk, Job};
pub use collisions::{Candidate, Collision, CollisionPage, RowPosition};
pub use database::{
    Database, DatabaseError, FilePlace, FilesId, FilesState, Filter, MadeBy, ManualEntryPage,
    NewAttempt, NewAttempts, NewRerunRequest, NewVersion, Page, PartitionMode, RecordedFile,
    Search, StoredCandidate, StoredCollision, StoredCollisionPage, StoredContent, StoredFact,
    StoredFile, StoredFileOrigin, StoredManualEntry, StoredValue, StoredVersion, VersionContent,
};
pub use engine::Engine;
pub use error::EngineError;
pub use file_checks::{
    ChangedFile, ChangedFiles, CheckedFiles, FileCheck, FileProblem, RecordedFiles,
};
pub use files::{
    CompletedFile, FileHashing, FileWriter, FilesFolder, InputFile, InputFolders, OutputFolders,
    PartitionFolders, PublishError, PublishLock, WrittenFiles,
};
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
pub use rules::{
    Cardinality, ImplementationVersion, Input, InputId, InputRole, Output, Rule, RuleId,
};
pub use running::Frontier;
pub use runs::{
    AnchorId, AttemptEnding, AttemptFailure, AttemptId, ChunkCounts, FailureKind, JobCounts, JobId,
    Observation, Observed, RerunRequest, RunEnding, RunId, StoredAttempt, StoredJob, StoredMatch,
    StoredRun,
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

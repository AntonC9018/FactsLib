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
mod lookup;
mod manual_entries;
mod matching;
mod projection;
mod reading;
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

pub use batch::{BatchRow, FactBatch, RowKind, ValueError};
pub use changes::{ChangeCounts, ChangeSet};
pub use chunk::{Chunk, Job};
pub use collisions::{Candidate, Collision, CollisionPage, JobKey};
pub use database::{
    Database, DatabaseError, Filter, MadeBy, ManualEntryPage, NewAttempt, NewAttempts,
    NewRerunRequest, NewVersion, Page, PartitionMode, Search, StoredCandidate, StoredCollision,
    StoredCollisionPage, StoredContent, StoredFact, StoredManualEntry, StoredValue, StoredVersion,
    VersionContent,
};
pub use engine::Engine;
pub use error::EngineError;
pub use lookup::{
    Comparison, Condition, Lookup, Match, MatchBlocks, MatchCondition, NullCheck, Pick, PickOrder,
    SearchedValue, SetLookup,
};
pub use manual_entries::{OutdatedManualEntry, OutdatedManualEntryPage};
pub use projection::{Projection, hash_projection};
pub use rules::{Cardinality, Input, InputId, InputRole, Output, Rule, RuleId};
pub use running::Frontier;
pub use runs::{
    AnchorId, AttemptEnding, AttemptFailure, AttemptId, ChunkCounts, FailureKind, JobCounts, JobId,
    Observation, Observed, RerunRequest, RunEnding, RunId, StoredAttempt, StoredJob, StoredMatch,
    StoredRun,
};
pub use schema::{
    DeclarationError, FactId, FolderId, Keep, Kind, KindId, PartitionId, Property, PropertyId,
    PropertyRole, PropertyType, SaveNumber, Schema, VersionId, properties_with_ids,
};
pub use value::{FileMeta, Fingerprint, Hash, Hasher, Timestamp, Value};

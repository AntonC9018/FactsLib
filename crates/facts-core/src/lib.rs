//! All decisions of the engine: staleness, orphans, picks and collisions.

#![forbid(unsafe_code)]

mod batch;
mod changes;
mod chunk;
mod chunk_plan;
mod database;
mod engine;
mod error;
mod projection;
mod rules;
mod run_lock;
mod running;
mod runs;
mod save_plan;
mod schema;
mod schema_difference;
mod validation;
mod value;

pub use batch::{BatchRow, FactBatch, RowKind, ValueError};
pub use changes::{ChangeCounts, ChangeSet};
pub use chunk::{Chunk, Job};
pub use database::{
    Database, DatabaseError, Filter, MadeBy, NewAttempt, NewAttempts, NewVersion, Page,
    PartitionMode, StoredContent, StoredFact, StoredValue, VersionContent,
};
pub use engine::Engine;
pub use error::EngineError;
pub use projection::{Projection, hash_projection};
pub use rules::{Cardinality, Input, InputId, InputRole, Output, Rule, RuleId};
pub use running::Frontier;
pub use runs::{
    AnchorId, AttemptEnding, AttemptFailure, AttemptId, ChunkCounts, FailureKind, JobCounts, JobId,
    Observation, RunEnding, RunId, StoredAttempt, StoredJob, StoredRun,
};
pub use schema::{
    DeclarationError, FactId, FolderId, Keep, Kind, KindId, PartitionId, Property, PropertyId,
    PropertyRole, PropertyType, Schema, VersionId, properties_with_ids,
};
pub use value::{FileMeta, Fingerprint, Hash, Hasher, Timestamp, Value};

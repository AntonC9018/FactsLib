//! All decisions of the engine: staleness, orphans, picks and collisions.

#![forbid(unsafe_code)]

mod batch;
mod changes;
mod database;
mod engine;
mod error;
mod save_plan;
mod schema;
mod schema_difference;
mod validation;
mod value;

pub use batch::{BatchRow, FactBatch, RowKind, ValueError};
pub use changes::{ChangeCounts, ChangeSet};
pub use database::{
    Database, DatabaseError, Filter, NewVersion, Page, PartitionMode, StoredContent, StoredFact,
    StoredValue, VersionContent,
};
pub use engine::Engine;
pub use error::EngineError;
pub use schema::{
    DeclarationError, FactId, FolderId, Keep, Kind, KindId, PartitionId, Property, PropertyId,
    PropertyRole, PropertyType, Schema, VersionId, properties_with_ids,
};
pub use value::{FileMeta, Fingerprint, Hash, Hasher, Timestamp, Value};

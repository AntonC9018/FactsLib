//! All decisions of the engine: staleness, orphans, picks and collisions.

#![forbid(unsafe_code)]

mod batch;
mod changes;
mod database;
mod engine;
mod schema;
mod value;

pub use batch::{BatchRow, FactBatch, RowKind, ValueError};
pub use changes::{ChangeCounts, ChangeSet};
pub use database::{
    Database, DatabaseError, Filter, NewVersion, Page, PartitionMode, StoredContent, StoredFact,
    StoredValue, VersionContent,
};
pub use engine::{Engine, EngineError};
pub use schema::{
    DeclarationError, FactId, FolderId, Keep, Kind, KindId, PartitionId, Property, PropertyId,
    PropertyRole, PropertyType, Schema, VersionId,
};
pub use value::{FileMeta, Fingerprint, Hash, Hasher, Timestamp, Value};

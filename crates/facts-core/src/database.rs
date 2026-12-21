//! Storage trait and database record types.

use std::error::Error;
use std::fmt;
use std::sync::atomic::AtomicBool;

use crate::batch::{BatchRow, FactBatch};
use crate::schema::{FactId, KindId, PartitionId, PropertyId, Schema, VersionId};
use crate::value::{Fingerprint, Hash, Timestamp};

/// A stored property value returned by the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredValue {
    Fingerprint(Fingerprint),
    File {
        folder: Option<String>,
        path: String,
        hash: Hash,
    },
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
    pub content: StoredContent,
}

/// The content of a new version to insert.
#[derive(Debug)]
pub enum VersionContent<'a> {
    Values(BatchRow<'a>),
    Retraction,
}

/// A single version record to write to storage.
#[derive(Debug)]
pub struct NewVersion<'a> {
    pub version: VersionId,
    pub fact: FactId,
    pub content: VersionContent<'a>,
    pub note: &'a str,
    pub recorded_at: Timestamp,
}

/// A filter over properties of a fact kind when reading a page.
#[derive(Debug, Clone)]
pub enum Filter {
    Equals(PropertyId, Option<Fingerprint>),
    And(Box<Filter>, Box<Filter>),
    Or(Box<Filter>, Box<Filter>),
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
    /// The database reported an error with its own `code`, or refused the password with code 0.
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
pub trait Database {
    fn begin(&mut self) -> Result<(), DatabaseError>;
    fn commit(&mut self) -> Result<(), DatabaseError>;
    fn roll_back(&mut self) -> Result<(), DatabaseError>;
    fn read_schema(&mut self) -> Result<Option<Schema>, DatabaseError>;
    fn create_tables(&mut self, schema: &Schema) -> Result<(), DatabaseError>;
    fn find_partition(&mut self, key: &[Fingerprint])
    -> Result<Option<PartitionId>, DatabaseError>;
    fn insert_partition(
        &mut self,
        id: PartitionId,
        key: &[Fingerprint],
    ) -> Result<(), DatabaseError>;
    fn take_ids(&mut self, count: u32) -> Result<i64, DatabaseError>;
    fn facts_by_key(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        keys: &[&[Fingerprint]],
    ) -> Result<Vec<Option<StoredFact>>, DatabaseError>;
    fn facts_of_kind(
        &mut self,
        partition: PartitionId,
        kind: KindId,
    ) -> Result<Vec<StoredFact>, DatabaseError>;
    fn insert_versions(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        versions: &[NewVersion<'_>],
    ) -> Result<(), DatabaseError>;
    fn current_page(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<Page, DatabaseError>;
}

#![expect(dead_code, unused_variables, clippy::todo, reason = "interface draft")]

use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KindId(pub u32);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PropertyId(pub u32);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FolderId(pub u32);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PartitionId(pub i64);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FactId(pub i64);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VersionId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertyType { Integer, Timestamp, Boolean, Text, Bytes, File }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep { Value, Fingerprint, Hash }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertyRole { Key, Required, Optional }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub name: String,
    pub property_type: PropertyType,
    pub keep: Keep,
    pub role: PropertyRole,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kind { pub name: String, pub properties: Vec<Property> }
#[derive(Debug)]
pub struct DeclarationError;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Schema;
impl Schema {
    pub fn add_kind(&mut self, name: &str) -> Result<KindId, DeclarationError> { todo!() }
    pub fn add_property(&mut self, kind: KindId, property: Property) -> Result<PropertyId, DeclarationError> { todo!() }
    pub fn add_partition_property(&mut self, property: Property) -> Result<PropertyId, DeclarationError> { todo!() }
    pub fn add_input_folder(&mut self, name: &str) -> Result<FolderId, DeclarationError> { todo!() }
    pub fn kinds(&self) -> &[Kind] { todo!() }
    pub fn partition_properties(&self) -> &[Property] { todo!() }
    pub fn input_folders(&self) -> &[String] { todo!() }
    pub fn kind_id(&self, name: &str) -> Option<KindId> { todo!() }
    pub fn property_id(&self, kind: KindId, name: &str) -> Option<PropertyId> { todo!() }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hash(pub [u8; 32]);
impl Hash {
    pub fn of_bytes(bytes: &[u8]) -> Self { todo!() }
}
/// Hashes large content in parts.
#[derive(Debug)]
pub struct Hasher;
impl Hasher {
    pub fn new() -> Self { todo!() }
    pub fn update(&mut self, bytes: &[u8]) { todo!() }
    pub fn finish(self) -> Hash { todo!() }
}
/// The value itself if `len` is under 32, otherwise its hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fingerprint { bytes: [u8; 32], len: u8 }
impl Fingerprint {
    pub fn of(value: Value<'_>) -> Option<Self> { todo!() }
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> { todo!() }
    pub fn as_bytes(&self) -> &[u8] { &self.bytes[..usize::from(self.len)] }
}
/// A point in time: 100 ns ticks since 1970 UTC. C# counts from year 1, so it subtracts
/// `DateTimeOffset.UnixEpoch.Ticks`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(pub i64);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileMeta { pub size: i64, pub modified_at: Timestamp, pub hash: Hash }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value<'a> {
    Missing,
    Integer(i64),
    Timestamp(Timestamp),
    Boolean(bool),
    Text(&'a str),
    Bytes(&'a [u8]),
    Hash(Hash),
    Fingerprint(Fingerprint),
    /// `folder` is `None` for a file a job wrote.
    File { folder: Option<&'a str>, path: &'a str, meta: FileMeta },
}

#[derive(Debug)]
pub struct ValueError;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind { Kind(KindId), PartitionKey }

/// Facts or keys of any kinds. Inside, each kind has one array per property.
#[derive(Debug)]
pub struct FactBatch;
impl FactBatch {
    /// Copies the property types, so it does not depend on the schema afterwards.
    pub fn new(schema: &Schema) -> Self { todo!() }
    pub fn add(&mut self, kind: RowKind) {}
    pub fn set(&mut self, property: PropertyId, value: Value<'_>) -> Result<(), ValueError> { todo!() }
    pub fn clear(&mut self) {}
    pub fn len(&self) -> usize { 0 }
    pub fn is_empty(&self) -> bool { true }
    pub fn row_kind(&self, row: usize) -> Option<RowKind> { todo!() }
    pub fn get(&self, row: usize, property: PropertyId) -> Option<Value<'_>> { todo!() }
}

/// One fact or key in a `FactBatch`.
#[derive(Debug, Clone, Copy)]
pub struct BatchRow<'a> { pub batch: &'a FactBatch, pub row: usize }

/// Copies what it is given. Facts and keys of a kind are kept in separate tables.
#[derive(Debug)]
pub struct ChangeSet;
impl ChangeSet {
    pub fn new(schema: &Schema) -> Self { todo!() }
    pub fn record(&mut self, facts: &FactBatch, note: &str) -> Result<(), ValueError> { todo!() }
    pub fn retract(&mut self, keys: &FactBatch, note: &str) -> Result<(), ValueError> { todo!() }
    pub fn rescan(&mut self, kind: KindId, facts: &FactBatch, note: &str) -> Result<(), ValueError> { todo!() }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChangeCounts { pub added: u32, pub changed: u32, pub retracted: u32, pub unchanged: u32 }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredValue {
    Fingerprint(Fingerprint),
    File { folder: Option<String>, path: String, hash: Hash },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredContent {
    Retracted,
    Present(Vec<Option<StoredValue>>),
}
#[derive(Debug)]
pub struct StoredFact {
    pub fact: FactId,
    pub key: Vec<Fingerprint>,
    pub content: StoredContent,
}
#[derive(Debug)]
pub enum VersionContent<'a> {
    Values(BatchRow<'a>),
    Retraction,
}
#[derive(Debug)]
pub struct NewVersion<'a> {
    pub version: VersionId,
    pub fact: FactId,
    pub content: VersionContent<'a>,
    pub note: &'a str,
    pub recorded_at: Timestamp,
}
#[derive(Debug)]
pub enum Filter {
    Equals(PropertyId, Option<Fingerprint>),
    And(Box<Filter>, Box<Filter>),
    Or(Box<Filter>, Box<Filter>),
}
#[derive(Debug)]
pub struct Page { pub facts: FactBatch, pub next_after: Option<FactId> }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartitionMode { Open, Create, OpenOrCreate }
#[derive(Debug)]
pub enum DatabaseError { Busy, Failed { code: i32, message: String }, Damaged { what: String }, Cancelled }

pub trait Database {
    fn begin(&mut self) -> Result<(), DatabaseError>;
    fn commit(&mut self) -> Result<(), DatabaseError>;
    fn roll_back(&mut self) -> Result<(), DatabaseError>;
    fn read_schema(&mut self) -> Result<Option<Schema>, DatabaseError>;
    fn create_tables(&mut self, schema: &Schema) -> Result<(), DatabaseError>;
    fn find_partition(&mut self, key: &FactBatch) -> Result<Option<PartitionId>, DatabaseError>;
    fn insert_partition(&mut self, id: PartitionId, key: &FactBatch) -> Result<(), DatabaseError>;
    fn take_ids(&mut self, count: u32) -> Result<i64, DatabaseError>;
    fn facts_by_key(&mut self, partition: PartitionId, kind: KindId, keys: &[BatchRow<'_>]) -> Result<Vec<Option<StoredFact>>, DatabaseError>;
    fn facts_of_kind(&mut self, partition: PartitionId, kind: KindId) -> Result<Vec<StoredFact>, DatabaseError>;
    fn insert_versions(&mut self, partition: PartitionId, kind: KindId, versions: &[NewVersion<'_>]) -> Result<(), DatabaseError>;
    fn current_page(&mut self, partition: PartitionId, kind: KindId, filter: Option<&Filter>, after: Option<FactId>, max_rows: u32, cancelled: &AtomicBool) -> Result<Page, DatabaseError>;
}

#[derive(Debug)]
pub enum EngineError {
    Declaration(DeclarationError),
    Value(ValueError),
    NeedsMigration,
    MigrationRefused,
    PartitionNotFound,
    PartitionExists,
    Cancelled,
    Database(DatabaseError),
    Internal(String),
}
#[derive(Debug)]
pub struct Engine<D> { database: D }
impl<D: Database> Engine<D> {
    pub fn open(database: D, schema: Schema) -> Result<Self, EngineError> { todo!() }
    pub fn schema(&self) -> &Schema { todo!() }
    pub fn needs_migration(&self) -> bool { todo!() }
    pub fn migrate(&mut self) -> Result<(), EngineError> { todo!() }
    pub fn open_partition(&mut self, key: &FactBatch, mode: PartitionMode) -> Result<PartitionId, EngineError> { todo!() }
    pub fn current_page(&mut self, partition: PartitionId, kind: KindId, filter: Option<&Filter>, after: Option<FactId>, max_rows: u32, cancelled: &AtomicBool) -> Result<Page, EngineError> { todo!() }
    pub fn save(&mut self, partition: PartitionId, changes: &ChangeSet, recorded_at: Timestamp, cancelled: &AtomicBool) -> Result<ChangeCounts, EngineError> { todo!() }
}
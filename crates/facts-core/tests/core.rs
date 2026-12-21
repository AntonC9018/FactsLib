use std::collections::HashMap;
use std::error::Error;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use facts_core::{
    BatchRow, ChangeCounts, ChangeSet, Database, DatabaseError, Engine, EngineError, FactBatch,
    FactId, FileMeta, Filter, Fingerprint, FolderId, Hash, Hasher, Keep, KindId, NewVersion, Page,
    PartitionId, PartitionMode, Property, PropertyId, PropertyRole, PropertyType, RowKind, Schema,
    StoredContent, StoredFact, StoredValue, Timestamp, Value, VersionContent, VersionId,
};

type Trace = Arc<Mutex<DbTrace>>;
type TestResult = Result<(), Box<dyn Error>>;

fn prop(name: &str, property_type: PropertyType, keep: Keep, role: PropertyRole) -> Property {
    Property {
        name: name.to_owned(),
        property_type,
        keep,
        role,
    }
}

fn fp(value: Value<'_>) -> Result<Fingerprint, Box<dyn Error>> {
    Fingerprint::of(value).ok_or_else(|| "expected fingerprint".into())
}

fn file_meta(size: i64, modified_at: i64, content: &[u8]) -> FileMeta {
    FileMeta {
        size,
        modified_at: Timestamp(modified_at),
        hash: Hash::of_bytes(content),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RecordedVersion {
    version: VersionId,
    fact: FactId,
    note: String,
    recorded_at: Timestamp,
    retracted: bool,
}

#[derive(Debug, Default, Clone)]
struct DbTrace {
    begins: usize,
    commits: usize,
    roll_backs: usize,
    take_id_calls: usize,
    versions: Vec<(PartitionId, KindId, RecordedVersion)>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Fault {
    #[default]
    None,
    CreateTables,
    InsertVersions,
    FactsByKeyLen,
    FactsByKeyMismatch,
    DuplicateFactsOfKind,
    CurrentPageCancelled,
}

#[derive(Debug, Default)]
struct MockDb {
    schema: Option<Schema>,
    next_id: i64,
    in_tx: bool,
    fault: Fault,
    trace: Trace,
    partitions: Vec<(PartitionId, Vec<Fingerprint>)>,
    facts: HashMap<(PartitionId, KindId, Vec<Fingerprint>), StoredFact>,
    saved_next_id: i64,
    saved_schema: Option<Schema>,
    saved_partitions: Vec<(PartitionId, Vec<Fingerprint>)>,
    saved_facts: HashMap<(PartitionId, KindId, Vec<Fingerprint>), StoredFact>,
    saved_versions_len: usize,
}

impl MockDb {
    fn new() -> (Self, Trace) {
        let trace = Arc::new(Mutex::new(DbTrace::default()));
        let db = Self {
            next_id: 1,
            trace: Arc::clone(&trace),
            ..Self::default()
        };
        (db, trace)
    }

    fn with_fault(fault: Fault) -> (Self, Trace) {
        let (mut db, trace) = Self::new();
        db.fault = fault;
        (db, trace)
    }

    fn with_trace<R>(&self, f: impl FnOnce(&mut DbTrace) -> R) -> Result<R, DatabaseError> {
        let mut guard = self.trace.lock().map_err(|err| DatabaseError::Damaged {
            what: format!("trace lock poisoned: {err}"),
        })?;
        Ok(f(&mut guard))
    }

    fn key_for_row(
        schema: &Schema,
        kind: KindId,
        row: BatchRow<'_>,
    ) -> Result<Vec<Fingerprint>, DatabaseError> {
        let kind_index = usize::try_from(kind.0)
            .ok()
            .ok_or_else(|| DatabaseError::Damaged {
                what: "invalid kind id".to_owned(),
            })?;
        let Some(kind_schema) = schema.kinds().get(kind_index) else {
            return Err(DatabaseError::Damaged {
                what: "unknown kind".to_owned(),
            });
        };
        let mut out = Vec::new();
        for (index, property) in kind_schema.properties.iter().enumerate() {
            if property.role != PropertyRole::Key {
                continue;
            }
            let prop_id = u32::try_from(index).map(PropertyId).ok().ok_or_else(|| {
                DatabaseError::Damaged {
                    what: "property index overflow".to_owned(),
                }
            })?;
            let Some(value) = row.batch.get(row.row, prop_id) else {
                return Err(DatabaseError::Damaged {
                    what: "missing key slot".to_owned(),
                });
            };
            let Some(fingerprint) = Fingerprint::of(value) else {
                return Err(DatabaseError::Damaged {
                    what: "missing key value".to_owned(),
                });
            };
            out.push(fingerprint);
        }
        Ok(out)
    }

    fn partition_key_for_batch(
        schema: &Schema,
        key: &FactBatch,
    ) -> Result<Vec<Fingerprint>, DatabaseError> {
        let mut out = Vec::new();
        for index in 0..schema.partition_properties().len() {
            let prop_id = u32::try_from(index).map(PropertyId).ok().ok_or_else(|| {
                DatabaseError::Damaged {
                    what: "property index overflow".to_owned(),
                }
            })?;
            let Some(value) = key.get(0, prop_id) else {
                return Err(DatabaseError::Damaged {
                    what: "missing partition key slot".to_owned(),
                });
            };
            let Some(fingerprint) = Fingerprint::of(value) else {
                return Err(DatabaseError::Damaged {
                    what: "missing partition key value".to_owned(),
                });
            };
            out.push(fingerprint);
        }
        Ok(out)
    }

    fn clone_stored_fact(fact: &StoredFact) -> StoredFact {
        StoredFact {
            fact: fact.fact,
            key: fact.key.clone(),
            content: fact.content.clone(),
        }
    }

    fn snapshot(&mut self) -> Result<(), DatabaseError> {
        self.saved_next_id = self.next_id;
        self.saved_schema.clone_from(&self.schema);
        self.saved_partitions.clone_from(&self.partitions);
        self.saved_facts = self
            .facts
            .iter()
            .map(|(k, v)| (k.clone(), Self::clone_stored_fact(v)))
            .collect();
        self.saved_versions_len = self.with_trace(|trace| trace.versions.len())?;
        Ok(())
    }

    fn restore(&mut self) -> Result<(), DatabaseError> {
        self.next_id = self.saved_next_id;
        self.schema.clone_from(&self.saved_schema);
        self.partitions.clone_from(&self.saved_partitions);
        self.facts = self
            .saved_facts
            .iter()
            .map(|(k, v)| (k.clone(), Self::clone_stored_fact(v)))
            .collect();
        let saved_len = self.saved_versions_len;
        self.with_trace(|trace| trace.versions.truncate(saved_len))
    }
}

fn encode_stored_values(
    prop_count: usize,
    row: BatchRow<'_>,
) -> Result<Vec<Option<StoredValue>>, DatabaseError> {
    let mut stored_values = Vec::with_capacity(prop_count);
    for index in 0..prop_count {
        let prop_id =
            u32::try_from(index)
                .map(PropertyId)
                .ok()
                .ok_or_else(|| DatabaseError::Damaged {
                    what: "property index overflow".to_owned(),
                })?;
        let value = row.batch.get(row.row, prop_id).unwrap_or(Value::Missing);
        let stored = match value {
            Value::Missing => None,
            Value::File { folder, path, meta } => Some(StoredValue::File {
                folder: folder.map(str::to_owned),
                path: path.to_owned(),
                hash: meta.hash,
            }),
            Value::Integer(_)
            | Value::Timestamp(_)
            | Value::Boolean(_)
            | Value::Text(_)
            | Value::Bytes(_)
            | Value::Hash(_)
            | Value::Fingerprint(_) => Fingerprint::of(value).map(StoredValue::Fingerprint),
        };
        stored_values.push(stored);
    }
    Ok(stored_values)
}

impl Database for MockDb {
    fn begin(&mut self) -> Result<(), DatabaseError> {
        assert!(!self.in_tx, "nested transaction");
        self.in_tx = true;
        self.with_trace(|trace| {
            trace.begins = trace.begins.saturating_add(1);
        })?;
        self.snapshot()
    }

    fn commit(&mut self) -> Result<(), DatabaseError> {
        assert!(self.in_tx, "commit outside transaction");
        self.in_tx = false;
        self.with_trace(|trace| {
            trace.commits = trace.commits.saturating_add(1);
        })
    }

    fn roll_back(&mut self) -> Result<(), DatabaseError> {
        assert!(self.in_tx, "roll_back outside transaction");
        self.in_tx = false;
        self.with_trace(|trace| {
            trace.roll_backs = trace.roll_backs.saturating_add(1);
        })?;
        self.restore()
    }

    fn read_schema(&mut self) -> Result<Option<Schema>, DatabaseError> {
        Ok(self.schema.clone())
    }

    fn create_tables(&mut self, schema: &Schema) -> Result<(), DatabaseError> {
        if self.fault == Fault::CreateTables {
            return Err(DatabaseError::Failed {
                code: 1,
                message: "create_tables failed".to_owned(),
            });
        }
        self.schema = Some(schema.clone());
        Ok(())
    }

    fn find_partition(&mut self, key: &FactBatch) -> Result<Option<PartitionId>, DatabaseError> {
        let Some(schema) = self.schema.as_ref() else {
            return Ok(None);
        };
        let encoded = Self::partition_key_for_batch(schema, key)?;
        Ok(self
            .partitions
            .iter()
            .find(|(_, existing)| existing == &encoded)
            .map(|(id, _)| *id))
    }

    fn insert_partition(&mut self, id: PartitionId, key: &FactBatch) -> Result<(), DatabaseError> {
        let Some(schema) = self.schema.as_ref() else {
            return Err(DatabaseError::Damaged {
                what: "missing schema".to_owned(),
            });
        };
        let encoded = Self::partition_key_for_batch(schema, key)?;
        self.partitions.push((id, encoded));
        Ok(())
    }

    fn take_ids(&mut self, count: u32) -> Result<i64, DatabaseError> {
        self.with_trace(|trace| {
            trace.take_id_calls = trace.take_id_calls.saturating_add(1);
        })?;
        let first = self.next_id;
        self.next_id =
            self.next_id
                .checked_add(i64::from(count))
                .ok_or_else(|| DatabaseError::Damaged {
                    what: "id overflow".to_owned(),
                })?;
        Ok(first)
    }

    fn facts_by_key(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        keys: &[BatchRow<'_>],
    ) -> Result<Vec<Option<StoredFact>>, DatabaseError> {
        if self.fault == Fault::FactsByKeyLen {
            return Ok(Vec::new());
        }
        let Some(schema) = self.schema.as_ref() else {
            return Err(DatabaseError::Damaged {
                what: "missing schema".to_owned(),
            });
        };
        let mut out = Vec::with_capacity(keys.len());
        for &row in keys {
            let key = Self::key_for_row(schema, kind, row)?;
            let found = self.facts.get(&(partition, kind, key)).map(|fact| {
                let mut cloned = Self::clone_stored_fact(fact);
                if self.fault == Fault::FactsByKeyMismatch {
                    cloned.key = Vec::new();
                }
                cloned
            });
            out.push(found);
        }
        Ok(out)
    }

    fn facts_of_kind(
        &mut self,
        partition: PartitionId,
        kind: KindId,
    ) -> Result<Vec<StoredFact>, DatabaseError> {
        let mut out: Vec<StoredFact> = self
            .facts
            .iter()
            .filter(|((p, k, _), _)| *p == partition && *k == kind)
            .map(|(_, fact)| Self::clone_stored_fact(fact))
            .collect();
        if self.fault == Fault::DuplicateFactsOfKind
            && let Some(first) = out.first().map(Self::clone_stored_fact)
        {
            out.push(first);
        }
        Ok(out)
    }

    fn insert_versions(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        versions: &[NewVersion<'_>],
    ) -> Result<(), DatabaseError> {
        if self.fault == Fault::InsertVersions {
            return Err(DatabaseError::Failed {
                code: 5,
                message: "write failed".to_owned(),
            });
        }
        let Some(schema) = self.schema.clone() else {
            return Err(DatabaseError::Damaged {
                what: "missing schema".to_owned(),
            });
        };
        let kind_index = usize::try_from(kind.0)
            .ok()
            .ok_or_else(|| DatabaseError::Damaged {
                what: "invalid kind id".to_owned(),
            })?;
        let Some(kind_schema) = schema.kinds().get(kind_index) else {
            return Err(DatabaseError::Damaged {
                what: "unknown kind".to_owned(),
            });
        };
        for version in versions {
            match version.content {
                VersionContent::Values(row) => {
                    let key = Self::key_for_row(&schema, kind, row)?;
                    let stored_values = encode_stored_values(kind_schema.properties.len(), row)?;
                    self.with_trace(|trace| {
                        trace.versions.push((
                            partition,
                            kind,
                            RecordedVersion {
                                version: version.version,
                                fact: version.fact,
                                note: version.note.to_owned(),
                                recorded_at: version.recorded_at,
                                retracted: false,
                            },
                        ));
                    })?;
                    self.facts.insert(
                        (partition, kind, key.clone()),
                        StoredFact {
                            fact: version.fact,
                            key,
                            content: StoredContent::Present(stored_values),
                        },
                    );
                }
                VersionContent::Retraction => {
                    let Some(existing) = self
                        .facts
                        .values_mut()
                        .find(|fact| fact.fact == version.fact)
                    else {
                        return Err(DatabaseError::Damaged {
                            what: "retract unknown fact".to_owned(),
                        });
                    };
                    existing.content = StoredContent::Retracted;
                    self.with_trace(|trace| {
                        trace.versions.push((
                            partition,
                            kind,
                            RecordedVersion {
                                version: version.version,
                                fact: version.fact,
                                note: version.note.to_owned(),
                                recorded_at: version.recorded_at,
                                retracted: true,
                            },
                        ));
                    })?;
                }
            }
        }
        Ok(())
    }

    fn current_page(
        &mut self,
        _partition: PartitionId,
        _kind: KindId,
        _filter: Option<&Filter>,
        _after: Option<FactId>,
        _max_rows: u32,
        _cancelled: &AtomicBool,
    ) -> Result<Page, DatabaseError> {
        if self.fault == Fault::CurrentPageCancelled {
            return Err(DatabaseError::Cancelled);
        }
        let Some(schema) = self.schema.as_ref() else {
            return Err(DatabaseError::Damaged {
                what: "missing schema".to_owned(),
            });
        };
        Ok(Page {
            facts: FactBatch::new(&Arc::new(schema.clone())),
            next_after: None,
        })
    }
}

fn read_trace(trace: &Trace) -> Result<DbTrace, Box<dyn Error>> {
    let guard = trace.lock().map_err(|err| err.to_string())?;
    Ok(guard.clone())
}

/// The schema, its kinds `doc` and `tag`, and its input folder.
type SampleSchema = (Arc<Schema>, KindId, KindId, FolderId);

fn sample_schema() -> Result<SampleSchema, Box<dyn Error>> {
    let mut schema = Schema::default();
    let _year = schema.add_partition_property(prop(
        "year",
        PropertyType::Integer,
        Keep::Value,
        PropertyRole::Key,
    ))?;
    let folder = schema.add_input_folder("scans")?;

    let doc = schema.add_kind("doc")?;
    let _ = schema.add_property(
        doc,
        prop("id", PropertyType::Text, Keep::Value, PropertyRole::Key),
    )?;
    let _ = schema.add_property(
        doc,
        prop(
            "title",
            PropertyType::Text,
            Keep::Value,
            PropertyRole::Required,
        ),
    )?;
    let _ = schema.add_property(
        doc,
        prop(
            "note",
            PropertyType::Text,
            Keep::Value,
            PropertyRole::Optional,
        ),
    )?;
    let _ = schema.add_property(
        doc,
        prop(
            "file",
            PropertyType::File,
            Keep::Value,
            PropertyRole::Optional,
        ),
    )?;
    let _ = schema.add_property(
        doc,
        prop(
            "secret",
            PropertyType::Text,
            Keep::Hash,
            PropertyRole::Optional,
        ),
    )?;
    let _ = schema.add_property(
        doc,
        prop(
            "digest",
            PropertyType::Bytes,
            Keep::Fingerprint,
            PropertyRole::Optional,
        ),
    )?;

    let tag = schema.add_kind("tag")?;
    let _ = schema.add_property(
        tag,
        prop("name", PropertyType::Text, Keep::Value, PropertyRole::Key),
    )?;
    let _ = schema.add_property(
        tag,
        prop(
            "active",
            PropertyType::Boolean,
            Keep::Value,
            PropertyRole::Required,
        ),
    )?;

    Ok((Arc::new(schema), doc, tag, folder))
}

fn year_key(schema: &Arc<Schema>, year: i64) -> Result<FactBatch, Box<dyn Error>> {
    let mut batch = FactBatch::new(schema);
    batch.add(RowKind::PartitionKey)?;
    batch.set(PropertyId(0), Value::Integer(year))?;
    Ok(batch)
}

fn open_migrated_engine(
    schema: &Arc<Schema>,
    fault: Fault,
) -> Result<(Engine<MockDb>, PartitionId, Trace), Box<dyn Error>> {
    let (db, trace) = MockDb::with_fault(fault);
    let mut engine = Engine::open(db, Arc::clone(schema))?;
    engine.migrate()?;
    let pid = engine.open_partition(&year_key(schema, 2026)?, PartitionMode::Create)?;
    Ok((engine, pid, trace))
}

fn doc_row(
    batch: &mut FactBatch,
    kind: KindId,
    id: &str,
    title: &str,
    file: Option<Value<'_>>,
) -> Result<(), Box<dyn Error>> {
    batch.add(RowKind::Kind(kind))?;
    batch.set(PropertyId(0), Value::Text(id))?;
    batch.set(PropertyId(1), Value::Text(title))?;
    if let Some(val) = file {
        batch.set(PropertyId(3), val)?;
    }
    Ok(())
}

#[test]
fn schema_kind_and_property_rules() -> TestResult {
    let mut schema = Schema::default();
    assert!(schema.add_kind("").is_err());
    let k = schema.add_kind("doc")?;
    assert_eq!(k, KindId(0));
    assert!(schema.add_kind("doc").is_err());
    assert_eq!(schema.kind_id("doc"), Some(KindId(0)));
    assert_eq!(schema.kind_id("missing"), None);

    assert!(
        schema
            .add_property(
                KindId(99),
                prop("a", PropertyType::Integer, Keep::Value, PropertyRole::Key)
            )
            .is_err()
    );
    assert!(
        schema
            .add_property(
                k,
                prop("", PropertyType::Integer, Keep::Value, PropertyRole::Key)
            )
            .is_err()
    );
    assert!(
        schema
            .add_property(
                k,
                prop("f", PropertyType::File, Keep::Value, PropertyRole::Key)
            )
            .is_err()
    );
    assert!(
        schema
            .add_property(
                k,
                prop("f", PropertyType::File, Keep::Hash, PropertyRole::Optional)
            )
            .is_err()
    );
    for ty in [
        PropertyType::Integer,
        PropertyType::Timestamp,
        PropertyType::Boolean,
    ] {
        assert!(
            schema
                .add_property(k, prop("x", ty, Keep::Hash, PropertyRole::Required))
                .is_err()
        );
        assert!(
            schema
                .add_property(k, prop("x", ty, Keep::Fingerprint, PropertyRole::Optional))
                .is_err()
        );
    }

    let p0 = schema.add_property(
        k,
        prop("id", PropertyType::Text, Keep::Value, PropertyRole::Key),
    )?;
    assert_eq!(p0, PropertyId(0));
    assert_eq!(schema.property_id(k, "id"), Some(PropertyId(0)));
    assert_eq!(schema.property_id(k, "nope"), None);
    assert!(
        schema
            .add_property(
                k,
                prop(
                    "id",
                    PropertyType::Integer,
                    Keep::Value,
                    PropertyRole::Optional
                )
            )
            .is_err()
    );
    Ok(())
}

#[test]
fn schema_partition_and_folder_rules() -> TestResult {
    let mut schema = Schema::default();
    assert!(
        schema
            .add_partition_property(prop(
                "p",
                PropertyType::Integer,
                Keep::Value,
                PropertyRole::Required
            ))
            .is_err()
    );
    assert!(
        schema
            .add_partition_property(prop(
                "p",
                PropertyType::File,
                Keep::Value,
                PropertyRole::Key
            ))
            .is_err()
    );
    assert!(
        schema
            .add_partition_property(prop(
                "p",
                PropertyType::Integer,
                Keep::Hash,
                PropertyRole::Key
            ))
            .is_err()
    );
    let pk = schema.add_partition_property(prop(
        "year",
        PropertyType::Integer,
        Keep::Value,
        PropertyRole::Key,
    ))?;
    assert_eq!(pk, PropertyId(0));
    assert!(
        schema
            .add_partition_property(prop(
                "year",
                PropertyType::Integer,
                Keep::Value,
                PropertyRole::Key
            ))
            .is_err()
    );

    assert!(schema.add_input_folder("").is_err());
    let f = schema.add_input_folder("scans")?;
    assert_eq!(f, FolderId(0));
    assert!(schema.add_input_folder("scans").is_err());
    assert_eq!(schema.input_folders(), &["scans".to_owned()]);
    Ok(())
}

#[test]
fn hash_and_fingerprint_rules() -> TestResult {
    let direct = Hash::of_bytes(b"hello world");
    let mut hasher = Hasher::default();
    hasher.update(b"hello ");
    hasher.update(b"world");
    assert_eq!(direct, hasher.finish());

    assert_eq!(Fingerprint::of(Value::Missing), None);
    assert_eq!(fp(Value::Integer(42))?.as_bytes(), &42i64.to_le_bytes());
    assert_eq!(
        fp(Value::Timestamp(Timestamp(-7)))?.as_bytes(),
        &(-7i64).to_le_bytes()
    );
    assert_eq!(fp(Value::Boolean(true))?.as_bytes(), &[1u8]);
    assert_eq!(fp(Value::Boolean(false))?.as_bytes(), &[0u8]);

    let short_31 = "a".repeat(31);
    assert_eq!(fp(Value::Text(&short_31))?.as_bytes(), short_31.as_bytes());
    let exact_32 = "a".repeat(32);
    assert_eq!(
        fp(Value::Text(&exact_32))?.as_bytes(),
        &Hash::of_bytes(exact_32.as_bytes()).0
    );
    let bytes_31 = [7u8; 31];
    assert_eq!(fp(Value::Bytes(&bytes_31))?.as_bytes(), &bytes_31);
    let bytes_40 = [9u8; 40];
    assert_eq!(
        fp(Value::Bytes(&bytes_40))?.as_bytes(),
        &Hash::of_bytes(&bytes_40).0
    );

    let h = Hash::of_bytes(b"secret");
    assert_eq!(fp(Value::Hash(h))?.as_bytes(), &h.0);
    let existing = fp(Value::Text("abc"))?;
    assert_eq!(fp(Value::Fingerprint(existing))?, existing);

    let meta = file_meta(123, 456, b"file-bytes");
    assert_eq!(
        fp(Value::File {
            folder: Some("scans"),
            path: "a.pdf",
            meta,
        })?
        .as_bytes(),
        &meta.hash.0
    );

    assert!(Fingerprint::from_bytes(&[0u8; 32]).is_some());
    assert!(Fingerprint::from_bytes(&[0u8; 33]).is_none());
    Ok(())
}

#[test]
fn fact_batch_columns_and_invalid_states() -> TestResult {
    let (schema, doc, tag, _folder) = sample_schema()?;
    let mut batch = FactBatch::new(&schema);
    assert!(batch.is_empty());
    assert_eq!(batch.len(), 0);
    assert!(batch.set(PropertyId(0), Value::Text("x")).is_err());

    assert!(batch.add(RowKind::Kind(KindId(99))).is_err());
    assert!(batch.is_empty());
    assert_eq!(batch.row_kind(0), None);
    assert_eq!(batch.get(0, PropertyId(0)), None);

    let meta = file_meta(10, 20, b"pdf");
    let secret = Hash::of_bytes(b"pw");
    let digest = fp(Value::Bytes(b"digest"))?;

    doc_row(
        &mut batch,
        doc,
        "d1",
        "First",
        Some(Value::File {
            folder: Some("scans"),
            path: "d1.pdf",
            meta,
        }),
    )?;
    batch.set(PropertyId(1), Value::Text("Renamed"))?;
    batch.set(PropertyId(4), Value::Hash(secret))?;
    batch.set(PropertyId(5), Value::Fingerprint(digest))?;

    assert!(batch.set(PropertyId(0), Value::Integer(5)).is_err());
    assert!(batch.set(PropertyId(4), Value::Text("raw")).is_err());
    assert!(batch.set(PropertyId(5), Value::Bytes(b"raw")).is_err());
    assert!(batch.set(PropertyId(99), Value::Missing).is_err());

    batch.add(RowKind::Kind(tag))?;
    batch.set(PropertyId(0), Value::Text("t1"))?;
    batch.set(PropertyId(1), Value::Boolean(true))?;

    drop(schema);
    assert_eq!(batch.len(), 2);
    assert_eq!(batch.row_kind(0), Some(RowKind::Kind(doc)));
    assert_eq!(batch.get(0, PropertyId(0)), Some(Value::Text("d1")));
    assert_eq!(batch.get(0, PropertyId(1)), Some(Value::Text("Renamed")));
    assert_eq!(batch.get(0, PropertyId(2)), Some(Value::Missing));
    assert_eq!(
        batch.get(0, PropertyId(3)),
        Some(Value::File {
            folder: Some("scans"),
            path: "d1.pdf",
            meta,
        })
    );
    assert_eq!(batch.get(0, PropertyId(4)), Some(Value::Hash(secret)));
    assert_eq!(
        batch.get(0, PropertyId(5)),
        Some(Value::Fingerprint(digest))
    );
    assert_eq!(batch.get(0, PropertyId(6)), None);
    assert_eq!(batch.row_kind(1), Some(RowKind::Kind(tag)));
    assert_eq!(batch.get(1, PropertyId(1)), Some(Value::Boolean(true)));
    assert_eq!(batch.row_kind(2), None);
    assert_eq!(batch.get(2, PropertyId(0)), None);
    Ok(())
}

#[test]
fn engine_open_migrate_and_partitions() -> TestResult {
    let mut keyless = Schema::default();
    let _ = keyless.add_kind("empty")?;
    let (db, _) = MockDb::new();
    assert!(matches!(
        Engine::open(db, Arc::new(keyless)),
        Err(EngineError::Declaration(_))
    ));

    let (schema, doc, _tag, _folder) = sample_schema()?;
    let (db, trace) = MockDb::with_fault(Fault::CreateTables);
    let mut engine = Engine::open(db, schema.clone())?;
    assert!(engine.needs_migration());
    let key = year_key(&schema, 2026)?;
    assert!(matches!(
        engine.open_partition(&key, PartitionMode::OpenOrCreate),
        Err(EngineError::NeedsMigration)
    ));
    assert!(matches!(
        engine.migrate(),
        Err(EngineError::Database(DatabaseError::Failed { code: 1, .. }))
    ));
    assert_eq!(read_trace(&trace)?.roll_backs, 1);
    assert!(engine.needs_migration());

    let (db, _) = MockDb::new();
    let mut engine = Engine::open(db, schema.clone())?;
    engine.migrate()?;
    assert!(!engine.needs_migration());
    engine.migrate()?;

    let empty_key = FactBatch::new(&schema);
    assert!(matches!(
        engine.open_partition(&empty_key, PartitionMode::Create),
        Err(EngineError::Value(_))
    ));
    let mut wrong_kind = FactBatch::new(&schema);
    wrong_kind.add(RowKind::Kind(doc))?;
    assert!(matches!(
        engine.open_partition(&wrong_kind, PartitionMode::Create),
        Err(EngineError::Value(_))
    ));
    let mut missing_prop = FactBatch::new(&schema);
    missing_prop.add(RowKind::PartitionKey)?;
    assert!(matches!(
        engine.open_partition(&missing_prop, PartitionMode::Create),
        Err(EngineError::Value(_))
    ));

    assert!(matches!(
        engine.open_partition(&key, PartitionMode::Open),
        Err(EngineError::PartitionNotFound)
    ));
    let pid = engine.open_partition(&key, PartitionMode::Create)?;
    assert!(matches!(
        engine.open_partition(&key, PartitionMode::Create),
        Err(EngineError::PartitionExists)
    ));
    assert_eq!(engine.open_partition(&key, PartitionMode::Open)?, pid);
    assert_eq!(
        engine.open_partition(&key, PartitionMode::OpenOrCreate)?,
        pid
    );
    let pid2 = engine.open_partition(&year_key(&schema, 2027)?, PartitionMode::OpenOrCreate)?;
    assert_ne!(pid, pid2);

    let (mut db_diff, _) = MockDb::new();
    db_diff.schema = Some(Schema::clone(&schema));
    let mut modified = Schema::clone(&schema);
    let extra = modified.add_kind("extra")?;
    let _ = modified.add_property(
        extra,
        prop("id", PropertyType::Integer, Keep::Value, PropertyRole::Key),
    )?;
    let mut engine_diff = Engine::open(db_diff, Arc::new(modified))?;
    assert!(engine_diff.needs_migration());
    assert!(matches!(
        engine_diff.migrate(),
        Err(EngineError::MigrationRefused)
    ));
    Ok(())
}

#[test]
fn changeset_validation_errors() -> TestResult {
    let (schema, doc, tag, _folder) = sample_schema()?;
    let mut changes = ChangeSet::new(&schema);

    let mut bad = FactBatch::new(&schema);
    bad.add(RowKind::Kind(doc))?;
    bad.set(PropertyId(0), Value::Text("d1"))?;
    assert!(changes.record(&bad, "bad").is_err());

    let mut bad_folder = FactBatch::new(&schema);
    doc_row(
        &mut bad_folder,
        doc,
        "d1",
        "T",
        Some(Value::File {
            folder: Some("unknown"),
            path: "a.pdf",
            meta: file_meta(1, 1, b"x"),
        }),
    )?;
    assert!(changes.record(&bad_folder, "bad").is_err());

    let mut bad_retract = FactBatch::new(&schema);
    doc_row(&mut bad_retract, doc, "d1", "T", None)?;
    assert!(changes.retract(&bad_retract, "bad").is_err());

    let mut wrong_rescan = FactBatch::new(&schema);
    wrong_rescan.add(RowKind::Kind(tag))?;
    wrong_rescan.set(PropertyId(0), Value::Text("t"))?;
    wrong_rescan.set(PropertyId(1), Value::Boolean(true))?;
    assert!(changes.rescan(doc, &wrong_rescan, "bad").is_err());

    let mut other_schema = Schema::default();
    let other_k = other_schema.add_kind("doc")?;
    let _ = other_schema.add_property(
        other_k,
        prop("id", PropertyType::Integer, Keep::Value, PropertyRole::Key),
    )?;
    let other_schema = Arc::new(other_schema);
    let mut other_batch = FactBatch::new(&other_schema);
    other_batch.add(RowKind::Kind(other_k))?;
    other_batch.set(PropertyId(0), Value::Integer(1))?;
    assert!(changes.record(&other_batch, "bad").is_err());

    let empty_other = FactBatch::new(&other_schema);
    assert!(changes.record(&empty_other, "empty-bad").is_err());
    assert!(changes.retract(&empty_other, "empty-bad").is_err());

    let (mut engine, pid, _) = open_migrated_engine(&schema, Fault::None)?;
    let other_changes = ChangeSet::new(&other_schema);
    assert!(matches!(
        engine.save(pid, &other_changes, Timestamp(1), &AtomicBool::new(false)),
        Err(EngineError::Value(_))
    ));
    Ok(())
}

#[test]
fn an_equal_schema_need_not_be_the_same_object() -> TestResult {
    let (engine_schema, _doc, tag, _folder) = sample_schema()?;
    let (batch_schema, ..) = sample_schema()?;
    let (changes_schema, ..) = sample_schema()?;
    let (mut engine, pid, _) = open_migrated_engine(&engine_schema, Fault::None)?;

    let mut facts = FactBatch::new(&batch_schema);
    facts.add(RowKind::Kind(tag))?;
    facts.set(PropertyId(0), Value::Text("rust"))?;
    facts.set(PropertyId(1), Value::Boolean(true))?;
    let mut changes = ChangeSet::new(&changes_schema);
    changes.record(&facts, "")?;
    let counts = engine.save(pid, &changes, Timestamp(1), &AtomicBool::new(false))?;
    assert_eq!(counts.added, 1);

    let key = year_key(&batch_schema, 2026)?;
    assert_eq!(engine.open_partition(&key, PartitionMode::Open)?, pid);
    Ok(())
}

#[test]
fn a_partition_key_of_another_schema_is_refused() -> TestResult {
    let (schema, ..) = sample_schema()?;
    let (mut engine, _, _) = open_migrated_engine(&schema, Fault::None)?;
    let mut other = Schema::clone(&schema);
    other.add_input_folder("another")?;
    let key = year_key(&Arc::new(other), 2026)?;
    assert!(matches!(
        engine.open_partition(&key, PartitionMode::Open),
        Err(EngineError::Value(_))
    ));
    Ok(())
}

#[test]
fn a_refused_batch_leaves_the_change_set_as_it_was() -> TestResult {
    let (schema, _doc, tag, _folder) = sample_schema()?;
    let (mut engine, pid, _) = open_migrated_engine(&schema, Fault::None)?;
    let mut facts = FactBatch::new(&schema);
    for name in ["a", "b"] {
        facts.add(RowKind::Kind(tag))?;
        facts.set(PropertyId(0), Value::Text(name))?;
        facts.set(PropertyId(1), Value::Boolean(true))?;
    }
    let mut changes = ChangeSet::new(&schema);
    changes.record(&facts, "both")?;
    facts.add(RowKind::Kind(tag))?;
    facts.set(PropertyId(0), Value::Text("c"))?;
    assert!(
        changes
            .record(&facts, "the last one is incomplete")
            .is_err()
    );

    let counts = engine.save(pid, &changes, Timestamp(1), &AtomicBool::new(false))?;
    assert_eq!(counts.added, 2);
    Ok(())
}

#[test]
fn save_tracks_file_hash_changes_and_noop_ids() -> TestResult {
    let (schema, doc, _tag, _folder) = sample_schema()?;
    let (mut engine, pid, trace) = open_migrated_engine(&schema, Fault::None)?;
    let cancelled = AtomicBool::new(false);

    let mut initial = FactBatch::new(&schema);
    doc_row(
        &mut initial,
        doc,
        "d1",
        "Title 1",
        Some(Value::File {
            folder: Some("scans"),
            path: "d1.pdf",
            meta: file_meta(100, 1000, b"content-1"),
        }),
    )?;
    doc_row(
        &mut initial,
        doc,
        "d2",
        "Title 2",
        Some(Value::File {
            folder: None,
            path: "out.pdf",
            meta: file_meta(50, 2000, b"job-file"),
        }),
    )?;
    let mut c1 = ChangeSet::new(&schema);
    c1.record(&initial, "initial")?;
    assert_eq!(
        engine.save(pid, &c1, Timestamp(10), &cancelled)?,
        ChangeCounts {
            added: 2,
            changed: 0,
            retracted: 0,
            unchanged: 0,
        }
    );

    // Changing only size and modified_at does not produce a new version or allocate ids.
    let take_calls_before = read_trace(&trace)?.take_id_calls;
    let mut same_hash = FactBatch::new(&schema);
    doc_row(
        &mut same_hash,
        doc,
        "d1",
        "Title 1",
        Some(Value::File {
            folder: Some("scans"),
            path: "d1.pdf",
            meta: file_meta(999, 9999, b"content-1"),
        }),
    )?;
    let mut c2 = ChangeSet::new(&schema);
    c2.record(&same_hash, "rescan-meta")?;
    assert_eq!(
        engine.save(pid, &c2, Timestamp(20), &cancelled)?,
        ChangeCounts {
            added: 0,
            changed: 0,
            retracted: 0,
            unchanged: 1,
        }
    );
    assert_eq!(read_trace(&trace)?.take_id_calls, take_calls_before);

    // Changing hash creates a new version.
    let mut diff_hash = FactBatch::new(&schema);
    doc_row(
        &mut diff_hash,
        doc,
        "d1",
        "Title 1",
        Some(Value::File {
            folder: Some("scans"),
            path: "d1.pdf",
            meta: file_meta(100, 1000, b"content-2"),
        }),
    )?;
    let mut c3 = ChangeSet::new(&schema);
    c3.record(&diff_hash, "edit")?;
    assert_eq!(
        engine.save(pid, &c3, Timestamp(30), &cancelled)?,
        ChangeCounts {
            added: 0,
            changed: 1,
            retracted: 0,
            unchanged: 0,
        }
    );
    assert_eq!(read_trace(&trace)?.versions.len(), 3);
    Ok(())
}

#[test]
fn save_retract_rescan_and_readd_reuse_fact_id() -> TestResult {
    let (schema, doc, _tag, _folder) = sample_schema()?;
    let (mut engine, pid, trace) = open_migrated_engine(&schema, Fault::None)?;
    let cancelled = AtomicBool::new(false);

    let mut seed = FactBatch::new(&schema);
    doc_row(&mut seed, doc, "d1", "One", None)?;
    doc_row(&mut seed, doc, "d2", "Two", None)?;
    let mut c1 = ChangeSet::new(&schema);
    c1.record(&seed, "seed")?;
    let _ = engine.save(pid, &c1, Timestamp(10), &cancelled)?;
    let trace_after_seed = read_trace(&trace)?;
    let d1_v = trace_after_seed.versions.first().map(|(_, _, v)| v);
    let d2_v = trace_after_seed.versions.get(1).map(|(_, _, v)| v);
    assert!(d1_v.is_some_and(|v| v.fact.0 == v.version.0));
    assert!(d2_v.is_some_and(|v| v.fact.0 == v.version.0));
    let d2_fact_id = d2_v.map(|v| v.fact);
    let d2_first_version = d2_v.map(|v| v.version);

    // Retract d2 (present) and d3 (absent).
    let mut retract_keys = FactBatch::new(&schema);
    retract_keys.add(RowKind::Kind(doc))?;
    retract_keys.set(PropertyId(0), Value::Text("d2"))?;
    retract_keys.add(RowKind::Kind(doc))?;
    retract_keys.set(PropertyId(0), Value::Text("d3"))?;
    let mut c2 = ChangeSet::new(&schema);
    c2.retract(&retract_keys, "remove")?;
    assert_eq!(
        engine.save(pid, &c2, Timestamp(20), &cancelled)?,
        ChangeCounts {
            added: 0,
            changed: 0,
            retracted: 1,
            unchanged: 1,
        }
    );

    // Rescan with only d4: retracts d1, ignores already-retracted d2, clears prior record of d1.
    let mut prior = FactBatch::new(&schema);
    doc_row(&mut prior, doc, "d1", "ChangedBeforeRescan", None)?;
    let mut scan = FactBatch::new(&schema);
    doc_row(&mut scan, doc, "d4", "Four", None)?;
    let mut c3 = ChangeSet::new(&schema);
    c3.record(&prior, "prior")?;
    c3.rescan(doc, &scan, "full-scan")?;
    assert_eq!(
        engine.save(pid, &c3, Timestamp(30), &cancelled)?,
        ChangeCounts {
            added: 1,
            changed: 0,
            retracted: 1,
            unchanged: 0,
        }
    );

    // Re-adding retracted d2 counts as added and reuses its original FactId.
    let mut readd = FactBatch::new(&schema);
    doc_row(&mut readd, doc, "d2", "Two again", None)?;
    let mut c4 = ChangeSet::new(&schema);
    c4.record(&readd, "back")?;
    assert_eq!(
        engine.save(pid, &c4, Timestamp(40), &cancelled)?,
        ChangeCounts {
            added: 1,
            changed: 0,
            retracted: 0,
            unchanged: 0,
        }
    );
    let last = read_trace(&trace)?;
    let last_version = last.versions.last().map(|(_, _, v)| v);
    assert_eq!(last_version.map(|v| v.fact), d2_fact_id);
    assert_eq!(last_version.map(|v| v.note.as_str()), Some("back"));
    assert_eq!(last_version.map(|v| v.recorded_at), Some(Timestamp(40)));
    assert_eq!(last_version.map(|v| v.retracted), Some(false));
    assert!(last_version.is_some_and(|v| Some(v.version.0) > d2_first_version.map(|f| f.0)));

    // Record then retract new key cancels out to unchanged.
    let mut temp_row = FactBatch::new(&schema);
    doc_row(&mut temp_row, doc, "temp", "Temp", None)?;
    let mut temp_key = FactBatch::new(&schema);
    temp_key.add(RowKind::Kind(doc))?;
    temp_key.set(PropertyId(0), Value::Text("temp"))?;
    let mut c5 = ChangeSet::new(&schema);
    c5.record(&temp_row, "add-temp")?;
    c5.retract(&temp_key, "drop-temp")?;
    assert_eq!(
        engine.save(pid, &c5, Timestamp(50), &cancelled)?,
        ChangeCounts {
            added: 0,
            changed: 0,
            retracted: 0,
            unchanged: 1,
        }
    );
    Ok(())
}

#[test]
fn current_page_validation_and_cancellation() -> TestResult {
    let (schema, doc, _tag, _folder) = sample_schema()?;
    let (mut engine, pid, _) = open_migrated_engine(&schema, Fault::None)?;
    let cancelled = AtomicBool::new(false);

    assert!(matches!(
        engine.current_page(pid, doc, None, None, 0, &cancelled),
        Err(EngineError::Value(_))
    ));
    assert!(matches!(
        engine.current_page(pid, KindId(9), None, None, 10, &cancelled),
        Err(EngineError::Value(_))
    ));
    let bad_prop = Filter::Equals(PropertyId(99), Some(fp(Value::Text("a"))?));
    assert!(matches!(
        engine.current_page(pid, doc, Some(&bad_prop), None, 10, &cancelled),
        Err(EngineError::Value(_))
    ));
    let bad_null = Filter::Equals(PropertyId(1), None);
    assert!(matches!(
        engine.current_page(pid, doc, Some(&bad_null), None, 10, &cancelled),
        Err(EngineError::Value(_))
    ));
    let good_filter = Filter::And(
        Box::new(Filter::Equals(PropertyId(2), None)),
        Box::new(Filter::Or(
            Box::new(Filter::Equals(PropertyId(0), Some(fp(Value::Text("d1"))?))),
            Box::new(Filter::Equals(PropertyId(1), Some(fp(Value::Text("t"))?))),
        )),
    );
    let _page = engine.current_page(pid, doc, Some(&good_filter), None, 10, &cancelled)?;

    let yes = AtomicBool::new(true);
    assert!(matches!(
        engine.current_page(pid, doc, None, None, 10, &yes),
        Err(EngineError::Cancelled)
    ));
    assert!(matches!(
        engine.save(pid, &ChangeSet::new(&schema), Timestamp(1), &yes),
        Err(EngineError::Cancelled)
    ));

    let (mut engine, pid, _) = open_migrated_engine(&schema, Fault::CurrentPageCancelled)?;
    assert!(matches!(
        engine.current_page(pid, doc, None, None, 10, &cancelled),
        Err(EngineError::Cancelled)
    ));
    Ok(())
}

#[test]
fn save_rolls_back_on_error_and_broken_invariants() -> TestResult {
    let (schema, doc, _tag, _folder) = sample_schema()?;
    let mut batch = FactBatch::new(&schema);
    doc_row(&mut batch, doc, "d1", "Title", None)?;
    let mut changes = ChangeSet::new(&schema);
    changes.record(&batch, "init")?;
    let cancelled = AtomicBool::new(false);

    let (mut engine, pid, trace) = open_migrated_engine(&schema, Fault::InsertVersions)?;
    assert!(matches!(
        engine.save(pid, &changes, Timestamp(1), &cancelled),
        Err(EngineError::Database(DatabaseError::Failed { code: 5, .. }))
    ));
    let t = read_trace(&trace)?;
    assert_eq!(t.roll_backs, 1);
    assert_eq!(t.versions, []);

    let (mut engine, pid, trace) = open_migrated_engine(&schema, Fault::FactsByKeyLen)?;
    assert!(matches!(
        engine.save(pid, &changes, Timestamp(1), &cancelled),
        Err(EngineError::Internal(_))
    ));
    assert_eq!(read_trace(&trace)?.roll_backs, 1);

    let (mut engine, pid, trace) = open_migrated_engine(&schema, Fault::FactsByKeyMismatch)?;
    let _ = engine.save(pid, &changes, Timestamp(1), &cancelled)?;
    assert!(matches!(
        engine.save(pid, &changes, Timestamp(2), &cancelled),
        Err(EngineError::Internal(_))
    ));
    assert_eq!(read_trace(&trace)?.roll_backs, 1);

    let (mut engine, pid, trace) = open_migrated_engine(&schema, Fault::DuplicateFactsOfKind)?;
    let _ = engine.save(pid, &changes, Timestamp(1), &cancelled)?;
    let mut rescan = ChangeSet::new(&schema);
    rescan.rescan(doc, &batch, "scan")?;
    assert!(matches!(
        engine.save(pid, &rescan, Timestamp(2), &cancelled),
        Err(EngineError::Internal(_))
    ));
    assert_eq!(read_trace(&trace)?.roll_backs, 1);
    Ok(())
}

#[test]
fn error_display_messages_are_non_empty() -> TestResult {
    let mut schema = Schema::default();
    let Some(decl_err) = schema.add_kind("").err() else {
        return Err("expected declaration error".into());
    };
    assert_ne!(decl_err.to_string(), "");

    let mut batch = FactBatch::new(&Arc::new(schema));
    let Some(val_err) = batch.set(PropertyId(0), Value::Missing).err() else {
        return Err("expected value error".into());
    };
    assert_ne!(val_err.to_string(), "");

    let db_errs = [
        DatabaseError::Busy,
        DatabaseError::Failed {
            code: 2,
            message: "boom".to_owned(),
        },
        DatabaseError::Damaged {
            what: "bad".to_owned(),
        },
        DatabaseError::Cancelled,
        DatabaseError::Internal("oops".to_owned()),
    ];
    for err in db_errs {
        assert_ne!(err.to_string(), "");
    }

    let engine_errs = [
        EngineError::Declaration(decl_err),
        EngineError::Value(val_err),
        EngineError::NeedsMigration,
        EngineError::MigrationRefused,
        EngineError::PartitionNotFound,
        EngineError::PartitionExists,
        EngineError::Cancelled,
        EngineError::Database(DatabaseError::Busy),
        EngineError::Internal("oops".to_owned()),
    ];
    for err in engine_errs {
        assert_ne!(err.to_string(), "");
    }
    Ok(())
}

struct SharedMockDb(Arc<Mutex<MockDb>>);

impl SharedMockDb {
    fn with_db<R>(
        &self,
        f: impl FnOnce(&mut MockDb) -> Result<R, DatabaseError>,
    ) -> Result<R, DatabaseError> {
        let mut guard = self.0.lock().map_err(|err| DatabaseError::Damaged {
            what: format!("mock db lock poisoned: {err}"),
        })?;
        f(&mut guard)
    }
}

impl Database for SharedMockDb {
    fn begin(&mut self) -> Result<(), DatabaseError> {
        self.with_db(MockDb::begin)
    }

    fn commit(&mut self) -> Result<(), DatabaseError> {
        self.with_db(MockDb::commit)
    }

    fn roll_back(&mut self) -> Result<(), DatabaseError> {
        self.with_db(MockDb::roll_back)
    }

    fn read_schema(&mut self) -> Result<Option<Schema>, DatabaseError> {
        self.with_db(MockDb::read_schema)
    }

    fn create_tables(&mut self, schema: &Schema) -> Result<(), DatabaseError> {
        self.with_db(|db| db.create_tables(schema))
    }

    fn find_partition(&mut self, key: &FactBatch) -> Result<Option<PartitionId>, DatabaseError> {
        self.with_db(|db| db.find_partition(key))
    }

    fn insert_partition(&mut self, id: PartitionId, key: &FactBatch) -> Result<(), DatabaseError> {
        self.with_db(|db| db.insert_partition(id, key))
    }

    fn take_ids(&mut self, count: u32) -> Result<i64, DatabaseError> {
        self.with_db(|db| db.take_ids(count))
    }

    fn facts_by_key(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        keys: &[BatchRow<'_>],
    ) -> Result<Vec<Option<StoredFact>>, DatabaseError> {
        self.with_db(|db| db.facts_by_key(partition, kind, keys))
    }

    fn facts_of_kind(
        &mut self,
        partition: PartitionId,
        kind: KindId,
    ) -> Result<Vec<StoredFact>, DatabaseError> {
        self.with_db(|db| db.facts_of_kind(partition, kind))
    }

    fn insert_versions(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        versions: &[NewVersion<'_>],
    ) -> Result<(), DatabaseError> {
        self.with_db(|db| db.insert_versions(partition, kind, versions))
    }

    fn current_page(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        filter: Option<&Filter>,
        _after: Option<FactId>,
        _max_rows: u32,
        _cancelled: &AtomicBool,
    ) -> Result<Page, DatabaseError> {
        if let Some(Filter::Equals(prop_id, _)) = filter {
            assert_eq!(*prop_id, PropertyId(1), "filter must use saved property id");
        }
        self.with_db(|db| {
            let Some(schema) = db.schema.as_ref() else {
                return Err(DatabaseError::Damaged {
                    what: "missing schema".to_owned(),
                });
            };
            let mut batch = FactBatch::new(&Arc::new(schema.clone()));
            let kind_schema = schema.kinds().get(usize::try_from(kind.0).unwrap_or(0));
            for ((p, k, _), fact) in &db.facts {
                if *p != partition || *k != kind {
                    continue;
                }
                if let StoredContent::Present(values) = &fact.content
                    && let Some(ks) = kind_schema
                {
                    batch
                        .add(RowKind::Kind(kind))
                        .map_err(|error| DatabaseError::Internal(error.to_string()))?;
                    for (idx, (prop, val)) in ks.properties.iter().zip(values.iter()).enumerate() {
                        if let Some(StoredValue::Fingerprint(fp_val)) = val {
                            let pid = u32::try_from(idx).map_or(PropertyId(0), PropertyId);
                            let decoded = match prop.property_type {
                                PropertyType::Integer => {
                                    let b: [u8; 8] = fp_val.as_bytes().try_into().unwrap_or([0; 8]);
                                    Value::Integer(i64::from_le_bytes(b))
                                }
                                PropertyType::Text => {
                                    let s = std::str::from_utf8(fp_val.as_bytes()).unwrap_or("");
                                    Value::Text(s)
                                }
                                PropertyType::Timestamp
                                | PropertyType::Boolean
                                | PropertyType::Bytes
                                | PropertyType::File => Value::Missing,
                            };
                            batch
                                .set(pid, decoded)
                                .map_err(|err| DatabaseError::Damaged {
                                    what: err.to_string(),
                                })?;
                        }
                    }
                }
            }
            Ok(Page {
                facts: batch,
                next_after: None,
            })
        })
    }
}

struct ReorderSchemaIds {
    schema: Arc<Schema>,
    p_env: PropertyId,
    p_year: PropertyId,
    k_doc: KindId,
    d_k1: PropertyId,
    d_k2: PropertyId,
    d_title: PropertyId,
    k_note: KindId,
    n_id: PropertyId,
}

fn build_reorder_pair() -> Result<(ReorderSchemaIds, ReorderSchemaIds), Box<dyn Error>> {
    let mut orig = Schema::default();
    orig.add_input_folder("alpha")?;
    orig.add_input_folder("beta")?;
    let p_env = orig.add_partition_property(prop(
        "env",
        PropertyType::Text,
        Keep::Value,
        PropertyRole::Key,
    ))?;
    let p_year = orig.add_partition_property(prop(
        "year",
        PropertyType::Integer,
        Keep::Value,
        PropertyRole::Key,
    ))?;
    let k_note = orig.add_kind("note")?;
    let n_id = orig.add_property(
        k_note,
        prop("id", PropertyType::Integer, Keep::Value, PropertyRole::Key),
    )?;
    let k_doc = orig.add_kind("doc")?;
    let d_k1 = orig.add_property(
        k_doc,
        prop("k1", PropertyType::Text, Keep::Value, PropertyRole::Key),
    )?;
    let d_title = orig.add_property(
        k_doc,
        prop(
            "title",
            PropertyType::Text,
            Keep::Value,
            PropertyRole::Required,
        ),
    )?;
    let d_k2 = orig.add_property(
        k_doc,
        prop("k2", PropertyType::Integer, Keep::Value, PropertyRole::Key),
    )?;

    let mut reordered = Schema::default();
    reordered.add_input_folder("beta")?;
    reordered.add_input_folder("alpha")?;
    let rp_year = reordered.add_partition_property(prop(
        "year",
        PropertyType::Integer,
        Keep::Value,
        PropertyRole::Key,
    ))?;
    let rp_env = reordered.add_partition_property(prop(
        "env",
        PropertyType::Text,
        Keep::Value,
        PropertyRole::Key,
    ))?;
    let rk_doc = reordered.add_kind("doc")?;
    let rd_title = reordered.add_property(
        rk_doc,
        prop(
            "title",
            PropertyType::Text,
            Keep::Value,
            PropertyRole::Required,
        ),
    )?;
    let rd_k2 = reordered.add_property(
        rk_doc,
        prop("k2", PropertyType::Integer, Keep::Value, PropertyRole::Key),
    )?;
    let rd_k1 = reordered.add_property(
        rk_doc,
        prop("k1", PropertyType::Text, Keep::Value, PropertyRole::Key),
    )?;
    let rk_note = reordered.add_kind("note")?;
    let rn_id = reordered.add_property(
        rk_note,
        prop("id", PropertyType::Integer, Keep::Value, PropertyRole::Key),
    )?;

    Ok((
        ReorderSchemaIds {
            schema: Arc::new(orig),
            p_env,
            p_year,
            k_doc,
            d_k1,
            d_k2,
            d_title,
            k_note,
            n_id,
        },
        ReorderSchemaIds {
            schema: Arc::new(reordered),
            p_env: rp_env,
            p_year: rp_year,
            k_doc: rk_doc,
            d_k1: rd_k1,
            d_k2: rd_k2,
            d_title: rd_title,
            k_note: rk_note,
            n_id: rn_id,
        },
    ))
}

fn doc_batch(
    ids: &ReorderSchemaIds,
    k1: &str,
    k2: i64,
    title: Option<&str>,
) -> Result<FactBatch, Box<dyn Error>> {
    let mut batch = FactBatch::new(&ids.schema);
    batch.add(RowKind::Kind(ids.k_doc))?;
    batch.set(ids.d_k1, Value::Text(k1))?;
    batch.set(ids.d_k2, Value::Integer(k2))?;
    if let Some(t) = title {
        batch.set(ids.d_title, Value::Text(t))?;
    }
    Ok(batch)
}

#[test]
fn order_independent_schema_reopen_translates_reads_writes_and_filters() -> TestResult {
    let (orig, reordered) = build_reorder_pair()?;
    let cancelled = AtomicBool::new(false);
    let shared = Arc::new(Mutex::new(MockDb::new().0));

    let pid = {
        let mut engine1 = Engine::open(SharedMockDb(Arc::clone(&shared)), orig.schema.clone())?;
        engine1.migrate()?;
        let mut pk1 = FactBatch::new(&orig.schema);
        pk1.add(RowKind::PartitionKey)?;
        pk1.set(orig.p_env, Value::Text("prod"))?;
        pk1.set(orig.p_year, Value::Integer(2026))?;
        let pid1 = engine1.open_partition(&pk1, PartitionMode::Create)?;
        let mut seed = doc_batch(&orig, "a", 10, Some("v1"))?;
        seed.add(RowKind::Kind(orig.k_note))?;
        seed.set(orig.n_id, Value::Integer(7))?;
        let mut cs = ChangeSet::new(&orig.schema);
        cs.record(&seed, "seed")?;
        engine1.save(pid1, &cs, Timestamp(1), &cancelled)?;
        pid1
    };

    let mut engine2 = Engine::open(SharedMockDb(Arc::clone(&shared)), reordered.schema.clone())?;
    assert!(!engine2.needs_migration());
    let mut rpk = FactBatch::new(&reordered.schema);
    rpk.add(RowKind::PartitionKey)?;
    rpk.set(reordered.p_year, Value::Integer(2026))?;
    rpk.set(reordered.p_env, Value::Text("prod"))?;
    let pid2 = engine2.open_partition(&rpk, PartitionMode::Open)?;
    assert_eq!(pid2, pid);

    let filter = Filter::Equals(reordered.d_title, Some(fp(Value::Text("v1"))?));
    let page = engine2.current_page(pid2, reordered.k_doc, Some(&filter), None, 10, &cancelled)?;
    assert_eq!(page.facts.len(), 1);
    assert_eq!(page.facts.get(0, reordered.d_k1), Some(Value::Text("a")));
    assert_eq!(page.facts.get(0, reordered.d_k2), Some(Value::Integer(10)));
    assert_eq!(
        page.facts.get(0, reordered.d_title),
        Some(Value::Text("v1"))
    );

    let mut rcs_same = ChangeSet::new(&reordered.schema);
    rcs_same.record(&doc_batch(&reordered, "a", 10, Some("v1"))?, "same")?;
    assert_eq!(
        engine2
            .save(pid2, &rcs_same, Timestamp(2), &cancelled)?
            .unchanged,
        1
    );

    let mut rcs_upd = ChangeSet::new(&reordered.schema);
    rcs_upd.record(&doc_batch(&reordered, "a", 10, Some("v2"))?, "update")?;
    assert_eq!(
        engine2
            .save(pid2, &rcs_upd, Timestamp(3), &cancelled)?
            .changed,
        1
    );

    let mut rcs_ret = ChangeSet::new(&reordered.schema);
    rcs_ret.retract(&doc_batch(&reordered, "a", 10, None)?, "drop")?;
    assert_eq!(
        engine2
            .save(pid2, &rcs_ret, Timestamp(4), &cancelled)?
            .retracted,
        1
    );

    let mut rcs_scan = ChangeSet::new(&reordered.schema);
    rcs_scan.rescan(
        reordered.k_doc,
        &doc_batch(&reordered, "b", 20, Some("v3"))?,
        "scan",
    )?;
    assert_eq!(
        engine2
            .save(pid2, &rcs_scan, Timestamp(5), &cancelled)?
            .added,
        1
    );

    let after = engine2.current_page(pid2, reordered.k_doc, None, None, 10, &cancelled)?;
    assert_eq!(after.facts.len(), 1);
    assert_eq!(after.facts.get(0, reordered.d_k1), Some(Value::Text("b")));
    assert_eq!(after.facts.get(0, reordered.d_k2), Some(Value::Integer(20)));
    assert_eq!(
        after.facts.get(0, reordered.d_title),
        Some(Value::Text("v3"))
    );
    Ok(())
}

#[test]
fn batch_rejects_negative_file_size() -> TestResult {
    let (schema, doc, _tag, _folder) = sample_schema()?;
    let mut batch = FactBatch::new(&schema);
    batch.add(RowKind::Kind(doc))?;
    batch.set(PropertyId(0), Value::Text("d1"))?;
    batch.set(PropertyId(1), Value::Text("Title"))?;
    let err = batch.set(
        PropertyId(2),
        Value::File {
            folder: Some("scans"),
            path: "bad.pdf",
            meta: file_meta(-1, 0, b"x"),
        },
    );
    assert!(err.is_err());
    Ok(())
}

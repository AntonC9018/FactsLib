use std::error::Error;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use facts_core::{
    AnchorId, AttemptEnding, AttemptEntryPage, AttemptId, AttemptsOf, BeforeAttempt, Cardinality,
    ChangeCounts, ChangeSet, Comparison, Database, DatabaseError, Engine, EngineError, FactBatch,
    FactId, FileMeta, FileOrigin, FilePlace, FileWriterId, FilesState, Filter, Fingerprint,
    FolderId, FrontierOptions, Hash, Hasher, ImplementationVersion, JobId, Keep, KindId, MadeBy,
    ManualEntryPage, Match, MatchBlocks, MatchCondition, Need, NewAttempts, NewRerunRequest,
    NewVersion, Observation, Page, PageRequest, PartitionId, PartitionMode, PropertyId,
    PropertyRole, PropertyType, RecordedFile, RelativePath, RelativePathBuf, RowKind, RuleId,
    RunEnding, RunId, RunPage, SaveNumber, Schema, StoredCollisionPage, StoredFact, StoredJob,
    StoredMatch, StoredRun, Timestamp, Value, VersionContent, VersionId, WhichJobs,
};
use facts_sqlite::{OpenMode, OpenOptions, SqliteDatabase};
use facts_test_support::{TempDbFile, file_meta, fp, init_sqlite, prop};

type Trace = Arc<Mutex<DbTrace>>;
type TestResult = Result<(), Box<dyn Error>>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct RecordedVersion {
    version: VersionId,
    fact: FactId,
    note: String,
    recorded_at: Timestamp,
    retracted: bool,
}

/// What the engine asked the database to do.
#[derive(Debug, Default, Clone)]
struct DbTrace {
    roll_backs: usize,
    take_id_calls: usize,
    versions: Vec<RecordedVersion>,
    searches: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    CreateTables,
    InsertVersions,
    FactsByKeyLen,
    FactsByKeyMismatch,
    DuplicateFactsOfKind,
    CurrentPageCancelled,
    TakeIdsOverflow,
}

/// A real database that notes what the engine does, and can fail or answer wrongly.
struct TestDb {
    database: SqliteDatabase,
    fault: Fault,
    trace: Trace,
    /// Deletes the file after the database was closed.
    _file: Arc<TempDbFile>,
}

impl TestDb {
    fn open(file: &Arc<TempDbFile>, fault: Fault) -> Result<(Self, Trace), Box<dyn Error>> {
        init_sqlite()?;
        let trace = Trace::default();
        let db = Self {
            database: SqliteDatabase::open(&OpenOptions {
                path: file.path_str()?,
                password: "",
                vfs: None,
                mode: OpenMode::OpenOrCreate,
                busy_timeout: Duration::from_millis(500),
            })?,
            fault,
            trace: Arc::clone(&trace),
            _file: Arc::clone(file),
        };
        Ok((db, trace))
    }

    fn create(fault: Fault) -> Result<(Self, Trace), Box<dyn Error>> {
        Self::open(&Arc::new(TempDbFile::new("core")), fault)
    }

    fn with_trace(&self, change: impl FnOnce(&mut DbTrace)) -> Result<(), DatabaseError> {
        let mut trace = self
            .trace
            .lock()
            .map_err(|err| DatabaseError::Internal(err.to_string()))?;
        change(&mut trace);
        Ok(())
    }
}

impl Database for TestDb {
    fn engine_folder(&self) -> Option<PathBuf> {
        self.database.engine_folder()
    }

    fn begin(&mut self) -> Result<(), DatabaseError> {
        self.database.begin()
    }

    fn begin_read(&mut self) -> Result<(), DatabaseError> {
        self.database.begin_read()
    }

    fn commit(&mut self) -> Result<(), DatabaseError> {
        self.database.commit()
    }

    fn roll_back(&mut self) -> Result<(), DatabaseError> {
        self.with_trace(|trace| trace.roll_backs = trace.roll_backs.saturating_add(1))?;
        self.database.roll_back()
    }

    fn read_schema(&mut self) -> Result<Option<Schema>, DatabaseError> {
        self.database.read_schema()
    }

    fn create_tables(&mut self, schema: &Schema) -> Result<(), DatabaseError> {
        self.database.create_tables(schema)?;
        if self.fault == Fault::CreateTables {
            return Err(DatabaseError::Failed {
                code: 1,
                message: "create_tables failed".to_owned(),
            });
        }
        Ok(())
    }

    fn files_state(&mut self) -> Result<FilesState, DatabaseError> {
        self.database.files_state()
    }

    fn renew_files_id(&mut self) -> Result<(), DatabaseError> {
        self.database.renew_files_id()
    }

    fn set_files_in_use(&mut self) -> Result<(), DatabaseError> {
        self.database.set_files_in_use()
    }

    fn find_partition(
        &mut self,
        key: &[Fingerprint],
    ) -> Result<Option<PartitionId>, DatabaseError> {
        self.database.find_partition(key)
    }

    fn insert_partition(
        &mut self,
        id: PartitionId,
        key: &[Fingerprint],
    ) -> Result<(), DatabaseError> {
        self.database.insert_partition(id, key)
    }

    fn take_ids(&mut self, count: u32) -> Result<i64, DatabaseError> {
        self.with_trace(|trace| trace.take_id_calls = trace.take_id_calls.saturating_add(1))?;
        if self.fault == Fault::TakeIdsOverflow {
            return Ok(i64::MAX);
        }
        self.database.take_ids(count)
    }

    fn facts_by_key(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        keys: &[&[Fingerprint]],
    ) -> Result<Vec<Option<StoredFact>>, DatabaseError> {
        let mut facts = self.database.facts_by_key(partition, kind, keys)?;
        if self.fault == Fault::FactsByKeyLen {
            facts.clear();
        }
        if self.fault == Fault::FactsByKeyMismatch {
            for fact in facts.iter_mut().flatten() {
                fact.key.clear();
            }
        }
        Ok(facts)
    }

    fn facts_output_by(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        rule: RuleId,
        anchors: &[AnchorId],
    ) -> Result<Vec<StoredFact>, DatabaseError> {
        self.database
            .facts_output_by(partition, kind, rule, anchors)
    }

    fn facts_of_kind(
        &mut self,
        partition: PartitionId,
        kind: KindId,
    ) -> Result<Vec<StoredFact>, DatabaseError> {
        let mut facts = self.database.facts_of_kind(partition, kind)?;
        if self.fault == Fault::DuplicateFactsOfKind {
            facts.extend(self.database.facts_of_kind(partition, kind)?);
        }
        Ok(facts)
    }

    fn insert_versions(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        versions: &[NewVersion<'_>],
    ) -> Result<(), DatabaseError> {
        self.database.insert_versions(partition, kind, versions)?;
        self.with_trace(|trace| {
            trace
                .versions
                .extend(versions.iter().map(|version| RecordedVersion {
                    version: version.version,
                    fact: version.fact,
                    note: version.note.to_owned(),
                    recorded_at: version.recorded_at,
                    retracted: matches!(version.content, VersionContent::Retraction(_)),
                }));
        })?;
        if self.fault == Fault::InsertVersions {
            return Err(DatabaseError::Failed {
                code: 5,
                message: "write failed".to_owned(),
            });
        }
        Ok(())
    }

    fn current_page(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<Page, DatabaseError> {
        if self.fault == Fault::CurrentPageCancelled {
            return Err(DatabaseError::Cancelled);
        }
        self.database
            .current_page(partition, kind, filter, after, max_rows, cancelled)
    }

    fn take_save_number(&mut self) -> Result<SaveNumber, DatabaseError> {
        self.database.take_save_number()
    }

    fn find_facts(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        keys: &[&[Fingerprint]],
    ) -> Result<Vec<Option<FactId>>, DatabaseError> {
        self.database.find_facts(partition, kind, keys)
    }

    fn withdraw_manual_entries(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        facts: &[FactId],
    ) -> Result<(), DatabaseError> {
        self.database
            .withdraw_manual_entries(partition, kind, facts)
    }

    fn insert_rerun_requests(
        &mut self,
        requests: &[NewRerunRequest<'_>],
    ) -> Result<(), DatabaseError> {
        self.database.insert_rerun_requests(requests)
    }

    fn jobs_versions(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        facts: &[FactId],
    ) -> Result<Vec<Option<VersionId>>, DatabaseError> {
        self.database.jobs_versions(partition, kind, facts)
    }

    fn versions(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        versions: &[VersionId],
    ) -> Result<FactBatch, DatabaseError> {
        self.database.versions(partition, kind, versions)
    }

    fn manual_entries(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<ManualEntryPage, DatabaseError> {
        self.database
            .manual_entries(partition, kind, filter, after, max_rows, cancelled)
    }

    fn collisions(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<StoredCollisionPage, DatabaseError> {
        self.database
            .collisions(partition, kind, filter, after, max_rows, cancelled)
    }

    fn facts_by_id(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        facts: &[FactId],
    ) -> Result<FactBatch, DatabaseError> {
        self.database.facts_by_id(partition, kind, facts)
    }

    fn fingerprints(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        properties: &[PropertyId],
        facts: &[FactId],
    ) -> Result<Vec<Vec<Option<Fingerprint>>>, DatabaseError> {
        self.database
            .fingerprints(partition, kind, properties, facts)
    }

    fn find_matches(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        conditions: &[(PropertyId, Comparison)],
        searches: &[Vec<Option<Fingerprint>>],
    ) -> Result<Vec<Vec<StoredMatch>>, DatabaseError> {
        self.with_trace(|trace| trace.searches = trace.searches.saturating_add(searches.len()))?;
        self.database
            .find_matches(partition, kind, conditions, searches)
    }

    fn facts_with_file(
        &mut self,
        partition: PartitionId,
        place: &FilePlace<'_>,
    ) -> Result<FactBatch, DatabaseError> {
        self.database.facts_with_file(partition, place)
    }

    fn update_file(
        &mut self,
        partition: PartitionId,
        place: &FilePlace<'_>,
        meta: &FileMeta,
    ) -> Result<(), DatabaseError> {
        self.database.update_file(partition, place, meta)
    }

    fn current_file_paths(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        property: PropertyId,
    ) -> Result<Vec<(FactId, RelativePathBuf)>, DatabaseError> {
        self.database.current_file_paths(partition, kind, property)
    }

    fn recorded_files(
        &mut self,
        partition: Option<PartitionId>,
        kind: KindId,
        property: PropertyId,
    ) -> Result<Vec<RecordedFile>, DatabaseError> {
        self.database.recorded_files(partition, kind, property)
    }

    fn written_files(&mut self) -> Result<Vec<(FileWriterId, u32)>, DatabaseError> {
        self.database.written_files()
    }

    fn insert_run(
        &mut self,
        run: RunId,
        partition: PartitionId,
        started_at: Timestamp,
    ) -> Result<(), DatabaseError> {
        self.database.insert_run(run, partition, started_at)
    }

    fn end_run(
        &mut self,
        run: RunId,
        ending: RunEnding,
        ended_at: Option<Timestamp>,
    ) -> Result<(), DatabaseError> {
        self.database.end_run(run, ending, ended_at)
    }

    fn find_run(&mut self, run: RunId) -> Result<Option<StoredRun>, DatabaseError> {
        self.database.find_run(run)
    }

    fn find_open_run(&mut self, partition: PartitionId) -> Result<Option<RunId>, DatabaseError> {
        self.database.find_open_run(partition)
    }

    fn open_runs(&mut self) -> Result<Vec<(PartitionId, RunId)>, DatabaseError> {
        self.database.open_runs()
    }

    fn jobs(
        &mut self,
        partition: PartitionId,
        rule: RuleId,
        which: WhichJobs<'_>,
    ) -> Result<Vec<StoredJob>, DatabaseError> {
        self.database.jobs(partition, rule, which)
    }

    fn runs(
        &mut self,
        partition: PartitionId,
        page: &PageRequest<'_, RunId>,
    ) -> Result<RunPage, DatabaseError> {
        self.database.runs(partition, page)
    }

    fn attempts(
        &mut self,
        partition: PartitionId,
        of: AttemptsOf<'_>,
        page: &PageRequest<'_, AttemptId>,
    ) -> Result<AttemptEntryPage, DatabaseError> {
        self.database.attempts(partition, of, page)
    }

    fn observations(
        &mut self,
        rule: RuleId,
        attempts: &[AttemptId],
    ) -> Result<Vec<Vec<Observation>>, DatabaseError> {
        self.database.observations(rule, attempts)
    }

    fn before_attempts(
        &mut self,
        attempts: &[AttemptId],
    ) -> Result<Vec<BeforeAttempt>, DatabaseError> {
        self.database.before_attempts(attempts)
    }

    fn keys(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        facts: &[FactId],
    ) -> Result<FactBatch, DatabaseError> {
        self.database.keys(partition, kind, facts)
    }

    fn makers(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        versions: &[VersionId],
    ) -> Result<Vec<Option<MadeBy>>, DatabaseError> {
        self.database.makers(partition, kind, versions)
    }

    fn insert_attempts(&mut self, attempts: &NewAttempts<'_>) -> Result<(), DatabaseError> {
        self.database.insert_attempts(attempts)
    }

    fn open_attempts(&mut self, run: RunId) -> Result<Vec<AttemptId>, DatabaseError> {
        self.database.open_attempts(run)
    }

    fn stopped_attempts(
        &mut self,
        partition: PartitionId,
    ) -> Result<Vec<AttemptId>, DatabaseError> {
        self.database.stopped_attempts(partition)
    }

    fn jobs_of_attempts(&mut self, attempts: &[AttemptId]) -> Result<Vec<JobId>, DatabaseError> {
        self.database.jobs_of_attempts(attempts)
    }

    fn end_attempts(
        &mut self,
        attempts: &[(AttemptId, AttemptEnding)],
        ended_at: Option<Timestamp>,
    ) -> Result<(), DatabaseError> {
        self.database.end_attempts(attempts, ended_at)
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
) -> Result<(Engine<TestDb>, PartitionId, Trace), Box<dyn Error>> {
    let (db, trace) = TestDb::create(fault)?;
    let mut engine = Engine::open(db, Arc::clone(schema), None)?;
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
            origin: FileOrigin::InputFolder("scans"),
            path: RelativePath::new("a.pdf")?,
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
            origin: FileOrigin::InputFolder("scans"),
            path: RelativePath::new("d1.pdf")?,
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
            origin: FileOrigin::InputFolder("scans"),
            path: RelativePath::new("d1.pdf")?,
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
    let (db, _) = TestDb::create(Fault::None)?;
    assert!(matches!(
        Engine::open(db, Arc::new(keyless), None),
        Err(EngineError::Declaration(_))
    ));

    let (schema, doc, _tag, _folder) = sample_schema()?;
    let (db, trace) = TestDb::create(Fault::CreateTables)?;
    assert!(matches!(
        Engine::open(db, schema.clone(), None),
        Err(EngineError::Database(DatabaseError::Failed { code: 1, .. }))
    ));
    assert_eq!(read_trace(&trace)?.roll_backs, 1);

    let file = Arc::new(TempDbFile::new("partitions"));
    let (db, _) = TestDb::open(&file, Fault::None)?;
    let mut engine = Engine::open(db, schema.clone(), None)?;
    assert!(engine.need().is_none());

    let key = year_key(&schema, 2026)?;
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

    let mut modified = Schema::clone(&schema);
    let extra = modified.add_kind("extra")?;
    let _ = modified.add_property(
        extra,
        prop("id", PropertyType::Integer, Keep::Value, PropertyRole::Key),
    )?;
    drop(engine);
    let (db, _) = TestDb::open(&file, Fault::None)?;
    let mut engine_diff = Engine::open(db, Arc::new(modified), None)?;
    assert_eq!(engine_diff.need(), Some(Need::Migration));
    assert!(matches!(
        engine_diff.migrate(),
        Err(EngineError::MigrationRefused(_))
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
            origin: FileOrigin::InputFolder("unknown"),
            path: RelativePath::new("a.pdf")?,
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
            origin: FileOrigin::InputFolder("scans"),
            path: RelativePath::new("d1.pdf")?,
            meta: file_meta(100, 1000, b"content-1"),
        }),
    )?;
    doc_row(
        &mut initial,
        doc,
        "d2",
        "Title 2",
        Some(Value::File {
            origin: FileOrigin::InputFolder("scans"),
            path: RelativePath::new("out.pdf")?,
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
            ..ChangeCounts::default()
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
            origin: FileOrigin::InputFolder("scans"),
            path: RelativePath::new("d1.pdf")?,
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
            ..ChangeCounts::default()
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
            origin: FileOrigin::InputFolder("scans"),
            path: RelativePath::new("d1.pdf")?,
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
            ..ChangeCounts::default()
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
    let d1_v = trace_after_seed.versions.first();
    let d2_v = trace_after_seed.versions.get(1);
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
            ..ChangeCounts::default()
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
            ..ChangeCounts::default()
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
            ..ChangeCounts::default()
        }
    );
    let last = read_trace(&trace)?;
    let last_version = last.versions.last();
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
            ..ChangeCounts::default()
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
    assert_eq!(read_trace(&trace)?.roll_backs, 1);
    let page = engine.current_page(pid, doc, None, None, 10, &cancelled)?;
    assert_eq!(page.facts.len(), 0);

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
        EngineError::MigrationRefused("different".to_owned()),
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

/// Declares each kind with its integer key properties.
fn schema_of(
    folders: &[&str],
    partition_key: &[&str],
    kinds: &[(&str, &[&str])],
) -> Result<Arc<Schema>, Box<dyn Error>> {
    let key = |name| prop(name, PropertyType::Integer, Keep::Value, PropertyRole::Key);
    let mut schema = Schema::default();
    for folder in folders {
        schema.add_input_folder(folder)?;
    }
    for name in partition_key {
        schema.add_partition_property(key(name))?;
    }
    for (kind, properties) in kinds {
        let kind = schema.add_kind(kind)?;
        for name in *properties {
            schema.add_property(kind, key(name))?;
        }
    }
    Ok(Arc::new(schema))
}

#[test]
fn migrate_names_what_was_added_removed_or_moved() -> TestResult {
    let file = Arc::new(TempDbFile::new("changed-declarations"));
    let (db, _) = TestDb::open(&file, Fault::None)?;
    let saved = schema_of(
        &["scans"],
        &["year", "env"],
        &[("doc", &["path", "size"]), ("tag", &["name"])],
    )?;
    Engine::open(db, saved, None)?;

    let doc: (&str, &[&str]) = ("doc", &["path", "size"]);
    let tag: (&str, &[&str]) = ("tag", &["name"]);
    let scans: &[&str] = &["scans"];
    let key: &[&str] = &["year", "env"];
    let cases = [
        (
            schema_of(&["scans", "mail"], key, &[doc, tag])?,
            "input folder 'mail' is new",
        ),
        (
            schema_of(&[], key, &[doc, tag])?,
            "input folder 'scans' is no longer declared",
        ),
        (
            schema_of(scans, &["env", "year"], &[doc, tag])?,
            "partition property 'env' must come after 'year'",
        ),
        (
            schema_of(scans, key, &[tag, doc])?,
            "kind 'tag' must come after 'doc'",
        ),
        (
            schema_of(scans, key, &[doc])?,
            "kind 'tag' is no longer declared",
        ),
        (
            schema_of(scans, key, &[("doc", &["size", "path"]), tag])?,
            "in kind 'doc', property 'size' must come after 'path'",
        ),
        (
            schema_of(scans, key, &[("doc", &["path", "author", "size"]), tag])?,
            "in kind 'doc', property 'author' is new",
        ),
    ];
    for (declared, expected) in cases {
        let (db, _) = TestDb::open(&file, Fault::None)?;
        let mut engine = Engine::open(db, declared, None)?;
        assert_eq!(engine.need(), Some(Need::Migration), "{expected}");
        match engine.migrate() {
            Err(EngineError::MigrationRefused(difference)) => assert_eq!(difference, expected),
            other => return Err(format!("expected '{expected}', got {other:?}").into()),
        }
    }
    Ok(())
}

#[test]
fn input_folders_can_be_declared_in_another_order() -> TestResult {
    let file = Arc::new(TempDbFile::new("folder-order"));
    let cancelled = AtomicBool::new(false);
    let kinds: &[(&str, &[&str])] = &[("doc", &["id"])];
    let doc = KindId(0);
    let (db, _) = TestDb::open(&file, Fault::None)?;
    Engine::open(db, schema_of(&["alpha", "beta"], &["year"], kinds)?, None)?;

    let declared = schema_of(&["beta", "alpha"], &["year"], kinds)?;
    let (db, _) = TestDb::open(&file, Fault::None)?;
    let mut engine = Engine::open(db, Arc::clone(&declared), None)?;
    assert!(engine.need().is_none());
    let partition = engine.open_partition(&year_key(&declared, 2026)?, PartitionMode::Create)?;
    let mut batch = FactBatch::new(&declared);
    batch.add(RowKind::Kind(doc))?;
    batch.set(PropertyId(0), Value::Integer(7))?;
    let mut changes = ChangeSet::new(&declared);
    changes.record(&batch, "first")?;
    engine.save(partition, &changes, Timestamp(1), &cancelled)?;

    // The facts of a page can be recorded again.
    let page = engine.current_page(partition, doc, None, None, 10, &cancelled)?;
    let mut again = ChangeSet::new(&declared);
    again.record(&page.facts, "again")?;
    let counts = engine.save(partition, &again, Timestamp(2), &cancelled)?;
    assert_eq!(counts.unchanged, 1);
    Ok(())
}

#[test]
fn batch_rejects_negative_file_size() -> TestResult {
    let (schema, doc, _tag, _folder) = sample_schema()?;
    let mut batch = FactBatch::new(&schema);
    batch.add(RowKind::Kind(doc))?;
    batch.set(PropertyId(0), Value::Text("d1"))?;
    batch.set(PropertyId(1), Value::Text("Title"))?;

    let err = batch
        .set(
            PropertyId(3),
            Value::File {
                origin: FileOrigin::InputFolder("scans"),
                path: RelativePath::new("bad.pdf")?,
                meta: file_meta(-1, 0, b"x"),
            },
        )
        .expect_err("negative file size must be rejected");
    assert!(err.to_string().contains("negative"), "{err}");
    assert_eq!(batch.get(0, PropertyId(3)), Some(Value::Missing));

    Ok(())
}

#[test]
fn save_plan_combinations() -> TestResult {
    let (schema, doc, tag, _folder) = sample_schema()?;
    let (mut engine, pid, _) = open_migrated_engine(&schema, Fault::None)?;
    let cancelled = AtomicBool::new(false);

    // Duplicate keys in a single record batch: last wins, single version written.
    let mut batch = FactBatch::new(&schema);
    doc_row(&mut batch, doc, "d1", "First", None)?;
    doc_row(&mut batch, doc, "d1", "Second", None)?;
    doc_row(&mut batch, doc, "d2", "Keep", None)?;
    let mut cs = ChangeSet::new(&schema);
    cs.record(&batch, "dup")?;
    let counts = engine.save(pid, &cs, Timestamp(1), &cancelled)?;
    assert_eq!(
        counts,
        ChangeCounts {
            added: 2,
            changed: 0,
            retracted: 0,
            unchanged: 0,
            ..ChangeCounts::default()
        }
    );

    // Retract followed by record with identical values in one ChangeSet -> unchanged.
    let mut key_batch = FactBatch::new(&schema);
    key_batch.add(RowKind::Kind(doc))?;
    key_batch.set(PropertyId(0), Value::Text("d1"))?;
    let mut same_batch = FactBatch::new(&schema);
    doc_row(&mut same_batch, doc, "d1", "Second", None)?;
    let mut cs = ChangeSet::new(&schema);
    cs.retract(&key_batch, "r")?;
    cs.record(&same_batch, "rec")?;
    let counts = engine.save(pid, &cs, Timestamp(2), &cancelled)?;
    assert_eq!(
        counts,
        ChangeCounts {
            added: 0,
            changed: 0,
            retracted: 0,
            unchanged: 1,
            ..ChangeCounts::default()
        }
    );

    // Rescan followed by retract of an included key, and recording a second kind together.
    let mut rescan_batch = FactBatch::new(&schema);
    doc_row(&mut rescan_batch, doc, "d1", "Second", None)?;
    let mut tag_batch = FactBatch::new(&schema);
    tag_batch.add(RowKind::Kind(tag))?;
    tag_batch.set(PropertyId(0), Value::Text("urgent"))?;
    tag_batch.set(PropertyId(1), Value::Boolean(true))?;
    let mut cs = ChangeSet::new(&schema);
    cs.rescan(doc, &rescan_batch, "scan")?;
    cs.retract(&key_batch, "drop d1")?;
    cs.record(&tag_batch, "add tag")?;
    let counts = engine.save(pid, &cs, Timestamp(3), &cancelled)?;
    assert_eq!(
        counts,
        ChangeCounts {
            added: 1,
            changed: 0,
            retracted: 2,
            unchanged: 0,
            ..ChangeCounts::default()
        }
    );

    // Empty rescan on tag retracts the existing tag.
    let empty_tags = FactBatch::new(&schema);
    let mut cs = ChangeSet::new(&schema);
    cs.rescan(tag, &empty_tags, "clear")?;
    let counts = engine.save(pid, &cs, Timestamp(4), &cancelled)?;
    assert_eq!(
        counts,
        ChangeCounts {
            added: 0,
            changed: 0,
            retracted: 1,
            unchanged: 0,
            ..ChangeCounts::default()
        }
    );
    Ok(())
}

#[test]
fn save_plan_optional_file_and_cancellation() -> TestResult {
    let (schema, doc, _tag, _folder) = sample_schema()?;
    let (mut engine, pid, _) = open_migrated_engine(&schema, Fault::None)?;
    let cancelled = AtomicBool::new(false);

    // Missing vs empty string on an optional property are distinct.
    let mut opt_batch = FactBatch::new(&schema);
    doc_row(&mut opt_batch, doc, "d3", "Opt", None)?;
    let mut cs = ChangeSet::new(&schema);
    cs.record(&opt_batch, "missing")?;
    assert_eq!(engine.save(pid, &cs, Timestamp(5), &cancelled)?.added, 1);

    let mut empty_str = FactBatch::new(&schema);
    doc_row(&mut empty_str, doc, "d3", "Opt", None)?;
    empty_str.set(PropertyId(2), Value::Text(""))?;
    let mut cs = ChangeSet::new(&schema);
    cs.record(&empty_str, "empty")?;
    assert_eq!(engine.save(pid, &cs, Timestamp(6), &cancelled)?.changed, 1);
    assert_eq!(
        engine.save(pid, &cs, Timestamp(7), &cancelled)?.unchanged,
        1
    );

    let mut back_missing = FactBatch::new(&schema);
    doc_row(&mut back_missing, doc, "d3", "Opt", None)?;
    let mut cs = ChangeSet::new(&schema);
    cs.record(&back_missing, "missing again")?;
    assert_eq!(engine.save(pid, &cs, Timestamp(8), &cancelled)?.changed, 1);

    // Changing only file path with identical hash counts as changed.
    let mut file_v1 = FactBatch::new(&schema);
    doc_row(
        &mut file_v1,
        doc,
        "d3",
        "Opt",
        Some(Value::File {
            origin: FileOrigin::InputFolder("scans"),
            path: RelativePath::new("a.pdf")?,
            meta: file_meta(5, 100, b"hello"),
        }),
    )?;
    let mut cs = ChangeSet::new(&schema);
    cs.record(&file_v1, "f1")?;
    assert_eq!(engine.save(pid, &cs, Timestamp(9), &cancelled)?.changed, 1);

    let mut file_v2 = FactBatch::new(&schema);
    doc_row(
        &mut file_v2,
        doc,
        "d3",
        "Opt",
        Some(Value::File {
            origin: FileOrigin::InputFolder("scans"),
            path: RelativePath::new("b.pdf")?,
            meta: file_meta(5, 100, b"hello"),
        }),
    )?;
    let mut cs = ChangeSet::new(&schema);
    cs.record(&file_v2, "f2")?;
    assert_eq!(engine.save(pid, &cs, Timestamp(10), &cancelled)?.changed, 1);

    // Cancellation during save rolls back cleanly.
    let cancel_now = AtomicBool::new(true);
    let err = engine.save(pid, &cs, Timestamp(11), &cancel_now);
    assert!(matches!(err, Err(EngineError::Cancelled)));
    cancel_now.store(false, Ordering::Release);
    assert_eq!(
        engine.save(pid, &cs, Timestamp(11), &cancel_now)?.unchanged,
        1
    );

    Ok(())
}

#[test]
fn take_ids_overflow_returns_internal_and_rolls_back() -> TestResult {
    let (schema, doc, _tag, _folder) = sample_schema()?;
    let file = Arc::new(TempDbFile::new("id_overflow"));
    let cancelled = AtomicBool::new(false);

    let (db, _) = TestDb::open(&file, Fault::None)?;
    let mut engine = Engine::open(db, Arc::clone(&schema), None)?;
    let pid = engine.open_partition(&year_key(&schema, 2026)?, PartitionMode::Create)?;
    drop(engine);

    let (db, trace) = TestDb::open(&file, Fault::TakeIdsOverflow)?;
    let mut engine = Engine::open(db, Arc::clone(&schema), None)?;
    let mut batch = FactBatch::new(&schema);
    doc_row(&mut batch, doc, "d1", "Title", None)?;
    let mut cs = ChangeSet::new(&schema);
    cs.record(&batch, "overflow")?;
    let err = engine.save(pid, &cs, Timestamp(1), &cancelled);
    assert!(matches!(err, Err(EngineError::Internal(_))), "{err:?}");
    assert_eq!(read_trace(&trace)?.roll_backs, 1);
    Ok(())
}

#[test]
fn schema_difference_catches_property_type_keep_and_role_changes() -> TestResult {
    let build = |prop_type, keep, role| -> Result<Arc<Schema>, Box<dyn Error>> {
        let mut s = Schema::default();
        let k = s.add_kind("item")?;
        s.add_property(
            k,
            prop("id", PropertyType::Integer, Keep::Value, PropertyRole::Key),
        )?;
        s.add_property(k, prop("v", prop_type, keep, role))?;
        Ok(Arc::new(s))
    };

    let base = build(PropertyType::Text, Keep::Value, PropertyRole::Required)?;
    let file = Arc::new(TempDbFile::new("schema_diff_prop"));
    {
        let (db, _) = TestDb::open(&file, Fault::None)?;
        Engine::open(db, Arc::clone(&base), None)?;
    }

    for (label, changed) in [
        (
            "type",
            build(PropertyType::Bytes, Keep::Value, PropertyRole::Required)?,
        ),
        (
            "keep",
            build(PropertyType::Text, Keep::Hash, PropertyRole::Required)?,
        ),
        (
            "role",
            build(PropertyType::Text, Keep::Value, PropertyRole::Optional)?,
        ),
    ] {
        let (db, _) = TestDb::open(&file, Fault::None)?;
        let mut engine = Engine::open(db, changed, None)?;
        assert_eq!(engine.need(), Some(Need::Migration), "{label}");
        let err = engine.migrate().expect_err("migrate must refuse change");
        assert!(
            matches!(err, EngineError::MigrationRefused(_)),
            "{label}: {err:?}"
        );
    }
    Ok(())
}

#[test]
fn matches_with_several_sets_do_not_search_for_each_pair_of_facts() -> TestResult {
    const RULE: RuleId = RuleId(0);
    let mut schema = Schema::default();
    let key = prop("Key", PropertyType::Integer, Keep::Value, PropertyRole::Key);
    let kinds = ["First", "Second", "Found"].map(|name| schema.add_kind(name));
    let [first, second, found] = kinds;
    let [first, second, found] = [first?, second?, found?];
    let first_key = schema.add_property(first, key.clone())?;
    let output = schema.add_kind("Output")?;
    schema.add_property(output, key.clone())?;
    let second_key = schema.add_property(second, key.clone())?;
    let found_first = schema.add_property(found, key)?;
    let found_second = schema.add_property(
        found,
        prop(
            "Second",
            PropertyType::Integer,
            Keep::Value,
            PropertyRole::Key,
        ),
    )?;
    schema.add_rule("gather", ImplementationVersion(1))?;
    schema.add_output(RULE, output, Cardinality::One)?;
    let sets = [
        (
            schema.add_lookup_set(RULE, "First", first)?,
            first_key,
            found_first,
        ),
        (
            schema.add_lookup_set(RULE, "Second", second)?,
            second_key,
            found_second,
        ),
    ];
    let input = schema.add_lookup_set(RULE, "Found", found)?;
    for (set, set_property, property) in sets {
        let conditions = vec![MatchCondition {
            property,
            comparison: Comparison::Equal,
            set_property,
        }];
        let matched = Match {
            set,
            conditions,
            null_checks: Vec::new(),
            blocks: MatchBlocks::Never,
        };
        schema.add_match(RULE, input, matched)?;
    }

    let schema = Arc::new(schema);
    let (db, trace) = TestDb::create(Fault::None)?;
    let mut engine = Engine::open(db, schema.clone(), None)?;
    let mut key = FactBatch::new(&schema);
    key.add(RowKind::PartitionKey)?;
    let partition = engine.open_partition(&key, PartitionMode::OpenOrCreate)?;
    let mut facts = FactBatch::new(&schema);
    for number in 0..10 {
        for (kind, properties) in [
            (first, &[first_key][..]),
            (second, &[second_key]),
            (found, &[found_first, found_second]),
        ] {
            facts.add(RowKind::Kind(kind))?;
            for &property in properties {
                facts.set(property, Value::Integer(number))?;
            }
        }
    }
    let mut changes = ChangeSet::new(&schema);
    changes.record(&facts, "test")?;
    engine.save(partition, &changes, Timestamp(0), &AtomicBool::new(false))?;

    let run = engine.start_run(partition, Timestamp(0))?;
    let mut frontier = engine.frontier(
        run,
        RULE,
        &FrontierOptions::default(),
        &AtomicBool::new(false),
    )?;
    trace.lock().map_err(|err| err.to_string())?.searches = 0;
    let chunk = engine.claim(&mut frontier, 1, Timestamp(0), &AtomicBool::new(false))?;
    assert_eq!(chunk.ok_or("no job")?.input_rows(0, input).len(), 10);
    let searches = trace.lock().map_err(|err| err.to_string())?.searches;
    assert!(
        searches <= 22,
        "one for each set and each of its facts, not {searches}"
    );
    Ok(())
}

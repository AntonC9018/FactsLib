//! End-to-end integration tests for `SqliteDatabase` with `Engine`.

use std::error::Error;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Once};

use facts_core::{
    ChangeCounts, ChangeSet, DatabaseError, Engine, EngineError, FactBatch, FileMeta, Filter,
    Fingerprint, Hash, Keep, KindId, PartitionMode, Property, PropertyId, PropertyRole,
    PropertyType, RowKind, Schema, Timestamp, Value,
};
use facts_sqlite::{OpenMode, SqliteDatabase};
use rusqlite::Connection;

type TestResult = Result<(), Box<dyn Error>>;

static INIT_SQLITE: Once = Once::new();
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

fn init_sqlite() -> TestResult {
    let mut err: Option<String> = None;
    INIT_SQLITE.call_once(|| {
        if let Err(e) = facts_sqlite_init::use_bundled() {
            err = Some(format!("{e:?}"));
        }
    });
    match err {
        Some(message) => Err(message.into()),
        None => Ok(()),
    }
}

struct TempDbFile {
    path: PathBuf,
}

impl TempDbFile {
    fn new(label: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = std::env::temp_dir().join(format!("factslib_sqlite_test_{label}_{pid}_{id}.db"));
        let file = Self { path };
        file.cleanup();
        file
    }

    fn path_str(&self) -> Result<&str, Box<dyn Error>> {
        self.path
            .to_str()
            .ok_or_else(|| "temp path is not valid UTF-8".into())
    }

    fn cleanup(&self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut full = self.path.as_os_str().to_os_string();
            full.push(suffix);
            if std::fs::remove_file(full).is_err() {
                // Best-effort cleanup for temp files that may not exist.
            }
        }
    }
}

impl Drop for TempDbFile {
    fn drop(&mut self) {
        self.cleanup();
    }
}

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

struct RichSchema {
    schema: Arc<Schema>,
    part_env: PropertyId,
    kind: KindId,
    key_id: PropertyId,
    ts: PropertyId,
    flag: PropertyId,
    text_val: PropertyId,
    bytes_val: PropertyId,
    text_hash: PropertyId,
    bytes_fp: PropertyId,
    file: PropertyId,
    opt_text: PropertyId,
    opt_file: PropertyId,
}

fn add_prop(
    schema: &mut Schema,
    kind: KindId,
    name: &str,
    property_type: PropertyType,
    keep: Keep,
    role: PropertyRole,
) -> Result<PropertyId, Box<dyn Error>> {
    Ok(schema.add_property(kind, prop(name, property_type, keep, role))?)
}

fn build_rich_schema() -> Result<RichSchema, Box<dyn Error>> {
    use PropertyRole::{Key, Optional, Required};
    use PropertyType::{Boolean, Bytes, File, Integer, Text, Timestamp as Ts};

    let mut schema = Schema::default();
    schema.add_input_folder("inputs")?;
    let part_env = schema.add_partition_property(prop("env", Text, Keep::Value, Key))?;
    let kind = schema.add_kind("artifact")?;
    let key_id = add_prop(&mut schema, kind, "id", Integer, Keep::Value, Key)?;
    let ts = add_prop(&mut schema, kind, "ts", Ts, Keep::Value, Required)?;
    let flag = add_prop(&mut schema, kind, "flag", Boolean, Keep::Value, Required)?;
    let text_val = add_prop(&mut schema, kind, "text_val", Text, Keep::Value, Required)?;
    let bytes_val = add_prop(&mut schema, kind, "bytes_val", Bytes, Keep::Value, Required)?;
    let text_hash = add_prop(&mut schema, kind, "text_hash", Text, Keep::Hash, Required)?;
    let bytes_fp = add_prop(
        &mut schema,
        kind,
        "bytes_fp",
        Bytes,
        Keep::Fingerprint,
        Required,
    )?;
    let file = add_prop(&mut schema, kind, "file", File, Keep::Value, Required)?;
    let opt_text = add_prop(&mut schema, kind, "opt_text", Text, Keep::Value, Optional)?;
    let opt_file = add_prop(&mut schema, kind, "opt_file", File, Keep::Value, Optional)?;
    Ok(RichSchema {
        schema: Arc::new(schema),
        part_env,
        kind,
        key_id,
        ts,
        flag,
        text_val,
        bytes_val,
        text_hash,
        bytes_fp,
        file,
        opt_text,
        opt_file,
    })
}

fn partition_key(rs: &RichSchema, env: &str) -> Result<FactBatch, Box<dyn Error>> {
    let mut batch = FactBatch::new(&rs.schema);
    batch.add(RowKind::PartitionKey)?;
    batch.set(rs.part_env, Value::Text(env))?;
    Ok(batch)
}

#[derive(Clone, Copy)]
struct ArtifactRow<'a> {
    id: i64,
    ts: i64,
    flag: bool,
    text: &'a str,
    bytes: &'a [u8],
    text_hash_src: &'a [u8],
    bytes_fp_src: &'a [u8],
    file_folder: Option<&'a str>,
    file_path: &'a str,
    file_size: i64,
    file_mtime: i64,
    file_content: &'a [u8],
    opt_text: Option<&'a str>,
    opt_file: Option<(&'a str, i64, i64, &'a [u8])>,
}

fn add_artifact(
    batch: &mut FactBatch,
    rs: &RichSchema,
    row: ArtifactRow<'_>,
) -> Result<(), Box<dyn Error>> {
    batch.add(RowKind::Kind(rs.kind))?;
    batch.set(rs.key_id, Value::Integer(row.id))?;
    batch.set(rs.ts, Value::Timestamp(Timestamp(row.ts)))?;
    batch.set(rs.flag, Value::Boolean(row.flag))?;
    batch.set(rs.text_val, Value::Text(row.text))?;
    batch.set(rs.bytes_val, Value::Bytes(row.bytes))?;
    batch.set(rs.text_hash, Value::Hash(Hash::of_bytes(row.text_hash_src)))?;
    batch.set(
        rs.bytes_fp,
        Value::Fingerprint(fp(Value::Bytes(row.bytes_fp_src))?),
    )?;
    batch.set(
        rs.file,
        Value::File {
            folder: row.file_folder,
            path: row.file_path,
            meta: file_meta(row.file_size, row.file_mtime, row.file_content),
        },
    )?;
    if let Some(opt) = row.opt_text {
        batch.set(rs.opt_text, Value::Text(opt))?;
    }
    if let Some((path, size, mtime, content)) = row.opt_file {
        batch.set(
            rs.opt_file,
            Value::File {
                folder: None,
                path,
                meta: file_meta(size, mtime, content),
            },
        )?;
    }
    Ok(())
}

struct SimpleSchema {
    schema: Arc<Schema>,
    p_key: PropertyId,
    kind: KindId,
    id_prop: PropertyId,
    val_prop: PropertyId,
}

fn open_simple_schema() -> Result<SimpleSchema, Box<dyn Error>> {
    let mut schema = Schema::default();
    let p_key = schema.add_partition_property(prop(
        "name",
        PropertyType::Text,
        Keep::Value,
        PropertyRole::Key,
    ))?;
    let kind = schema.add_kind("item")?;
    let id_prop = add_prop(
        &mut schema,
        kind,
        "id",
        PropertyType::Integer,
        Keep::Value,
        PropertyRole::Key,
    )?;
    let val_prop = add_prop(
        &mut schema,
        kind,
        "value",
        PropertyType::Text,
        Keep::Value,
        PropertyRole::Required,
    )?;
    Ok(SimpleSchema {
        schema: Arc::new(schema),
        p_key,
        kind,
        id_prop,
        val_prop,
    })
}

#[test]
fn open_errors_for_password_and_missing_existing_file() -> TestResult {
    init_sqlite()?;

    let pw_err = SqliteDatabase::open(":memory:", "secret", OpenMode::OpenOrCreate, 100);
    assert!(matches!(pw_err, Err(DatabaseError::Failed { .. })));

    let temp = TempDbFile::new("missing");
    let missing_err = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 100);
    assert!(matches!(missing_err, Err(DatabaseError::Failed { .. })));

    Ok(())
}

#[test]
fn migration_and_refusal_on_changed_schema() -> TestResult {
    init_sqlite()?;
    let temp = TempDbFile::new("migration");

    let simple = open_simple_schema()?;
    {
        let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenOrCreate, 500)?;
        let mut engine = Engine::open(db, simple.schema.clone())?;
        assert!(engine.needs_migration());
        engine.migrate()?;
        assert!(!engine.needs_migration());
    }

    // Reopening with the same schema needs no migration.
    {
        let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
        let engine = Engine::open(db, simple.schema.clone())?;
        assert!(!engine.needs_migration());
    }

    // Reopening with a changed schema refuses migration.
    let mut schema_v2 = Schema::clone(&simple.schema);
    add_prop(
        &mut schema_v2,
        simple.kind,
        "extra",
        PropertyType::Integer,
        Keep::Value,
        PropertyRole::Optional,
    )?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    let mut engine = Engine::open(db, Arc::new(schema_v2))?;
    assert!(engine.needs_migration());
    assert!(matches!(
        engine.migrate(),
        Err(EngineError::MigrationRefused)
    ));

    Ok(())
}

#[test]
fn partition_modes_and_isolation() -> TestResult {
    init_sqlite()?;
    let SimpleSchema {
        schema,
        p_key,
        kind,
        id_prop,
        val_prop,
    } = open_simple_schema()?;
    let db = SqliteDatabase::open(":memory:", "", OpenMode::OpenOrCreate, 500)?;
    let mut engine = Engine::open(db, schema.clone())?;
    engine.migrate()?;

    let mut key_a = FactBatch::new(&schema);
    key_a.add(RowKind::PartitionKey)?;
    key_a.set(p_key, Value::Text("alpha"))?;

    let mut key_b = FactBatch::new(&schema);
    key_b.add(RowKind::PartitionKey)?;
    key_b.set(p_key, Value::Text("beta"))?;

    assert!(matches!(
        engine.open_partition(&key_a, PartitionMode::Open),
        Err(EngineError::PartitionNotFound)
    ));
    let part_a = engine.open_partition(&key_a, PartitionMode::Create)?;
    assert!(matches!(
        engine.open_partition(&key_a, PartitionMode::Create),
        Err(EngineError::PartitionExists)
    ));
    assert_eq!(engine.open_partition(&key_a, PartitionMode::Open)?, part_a);
    assert_eq!(
        engine.open_partition(&key_a, PartitionMode::OpenOrCreate)?,
        part_a
    );
    let part_b = engine.open_partition(&key_b, PartitionMode::OpenOrCreate)?;
    assert_ne!(part_a, part_b);

    let cancel = AtomicBool::new(false);

    // Same fact key (id = 1) stored independently in each partition.
    let mut batch_a = FactBatch::new(&schema);
    batch_a.add(RowKind::Kind(kind))?;
    batch_a.set(id_prop, Value::Integer(1))?;
    batch_a.set(val_prop, Value::Text("from-alpha"))?;
    let mut cs_a = ChangeSet::new(&schema);
    cs_a.record(&batch_a, "seed a")?;
    engine.save(part_a, &cs_a, Timestamp(10), &cancel)?;

    let mut batch_b = FactBatch::new(&schema);
    batch_b.add(RowKind::Kind(kind))?;
    batch_b.set(id_prop, Value::Integer(1))?;
    batch_b.set(val_prop, Value::Text("from-beta"))?;
    let mut cs_b = ChangeSet::new(&schema);
    cs_b.record(&batch_b, "seed b")?;
    engine.save(part_b, &cs_b, Timestamp(20), &cancel)?;

    let page_a = engine.current_page(part_a, kind, None, None, 10, &cancel)?;
    let page_b = engine.current_page(part_b, kind, None, None, 10, &cancel)?;
    assert_eq!(page_a.facts.len(), 1);
    assert_eq!(page_b.facts.len(), 1);
    assert_eq!(
        page_a.facts.get(0, val_prop),
        Some(Value::Text("from-alpha"))
    );
    assert_eq!(
        page_b.facts.get(0, val_prop),
        Some(Value::Text("from-beta"))
    );

    Ok(())
}

#[test]
fn all_property_types_roundtrip_and_version_semantics() -> TestResult {
    init_sqlite()?;
    let temp = TempDbFile::new("types");
    let rs = build_rich_schema()?;
    let cancel = AtomicBool::new(false);

    let long_text = "x".repeat(48);
    let long_bytes = vec![0xAB_u8; 40];
    let short_bytes = vec![1_u8, 2, 3];

    let row1 = ArtifactRow {
        id: 1,
        ts: 1_700_000_000,
        flag: true,
        text: "short",
        bytes: &short_bytes,
        text_hash_src: b"hashed text payload",
        bytes_fp_src: b"short-fp",
        file_folder: Some("inputs"),
        file_path: "a/b.txt",
        file_size: 12,
        file_mtime: 100,
        file_content: b"file-v1",
        opt_text: Some("present"),
        opt_file: Some(("out/r1.bin", 4, 200, b"out1")),
    };
    let row2 = ArtifactRow {
        id: 2,
        ts: 1_700_000_050,
        flag: false,
        text: &long_text,
        bytes: &long_bytes,
        text_hash_src: b"another hashed text",
        bytes_fp_src: b"a very long byte sequence exceeding thirty-two bytes!",
        file_folder: None,
        file_path: "generated/out.dat",
        file_size: 99,
        file_mtime: 300,
        file_content: b"file-v2",
        opt_text: None,
        opt_file: None,
    };

    let part_id = run_version_lifecycle(temp.path_str()?, &rs, row1, row2, &cancel)?;

    let raw = Connection::open(temp.path_str()?)?;
    let version_count: i64 =
        raw.query_row("SELECT COUNT(*) FROM facts_k0_versions", [], |row| {
            row.get(0)
        })?;
    drop(raw);
    assert_eq!(version_count, 8);

    verify_reopened_rows_and_filters(
        temp.path_str()?,
        &rs,
        part_id,
        &short_bytes,
        &long_text,
        &long_bytes,
        &cancel,
    )?;
    verify_half_missing_values_are_found(temp.path_str()?, &rs, part_id, &cancel)
}

/// A value whose fingerprint is left when the value is gone must not just fail to match.
fn verify_half_missing_values_are_found(
    path: &str,
    rs: &RichSchema,
    part: facts_core::PartitionId,
    cancel: &AtomicBool,
) -> TestResult {
    for (property, column) in [(rs.opt_text, "p8"), (rs.opt_file, "p9_path")] {
        Connection::open(path)?
            .execute(&format!("UPDATE facts_k0_versions SET {column} = NULL"), [])?;
        let db = SqliteDatabase::open(path, "", OpenMode::OpenExisting, 500)?;
        let mut engine = Engine::open(db, rs.schema.clone())?;
        let missing = Filter::And(
            Box::new(Filter::Equals(rs.key_id, Some(fp(Value::Integer(1))?))),
            Box::new(Filter::Equals(property, None)),
        );
        assert!(matches!(
            engine.current_page(part, rs.kind, Some(&missing), None, 10, cancel),
            Err(EngineError::Database(DatabaseError::Damaged { .. }))
        ));
    }
    Ok(())
}

#[test]
fn a_column_lost_while_open_is_an_error_of_sqlite() -> TestResult {
    init_sqlite()?;
    let simple = open_simple_schema()?;
    let cancel = AtomicBool::new(false);
    let (temp, part) = seed_simple_db("lost_column", &simple)?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    let mut engine = Engine::open(db, simple.schema.clone())?;
    Connection::open(temp.path_str()?)?
        .execute_batch("ALTER TABLE facts_k0_versions RENAME COLUMN p1 TO lost")?;
    assert!(matches!(
        engine.current_page(part, simple.kind, None, None, 10, &cancel),
        Err(EngineError::Database(DatabaseError::Failed { code: 1, .. }))
    ));
    Ok(())
}

fn run_version_lifecycle(
    path: &str,
    rs: &RichSchema,
    row1: ArtifactRow<'_>,
    row2: ArtifactRow<'_>,
    cancel: &AtomicBool,
) -> Result<facts_core::PartitionId, Box<dyn Error>> {
    let db = SqliteDatabase::open(path, "", OpenMode::OpenOrCreate, 500)?;
    let mut engine = Engine::open(db, rs.schema.clone())?;
    engine.migrate()?;
    let pk = partition_key(rs, "prod")?;
    let part = engine.open_partition(&pk, PartitionMode::Create)?;

    let mut batch = FactBatch::new(&rs.schema);
    add_artifact(&mut batch, rs, row1)?;
    add_artifact(&mut batch, rs, row2)?;
    let mut cs = ChangeSet::new(&rs.schema);
    cs.record(&batch, "initial")?;
    assert_eq!(
        engine.save(part, &cs, Timestamp(1), cancel)?,
        ChangeCounts {
            added: 2,
            changed: 0,
            retracted: 0,
            unchanged: 0,
        }
    );

    // Identical values with different note, file mtime, and file size -> unchanged.
    let mut row1_same = row1;
    row1_same.file_size = 999;
    row1_same.file_mtime = 999_999;
    let mut same_batch = FactBatch::new(&rs.schema);
    add_artifact(&mut same_batch, rs, row1_same)?;
    let mut cs_same = ChangeSet::new(&rs.schema);
    cs_same.record(&same_batch, "different note only")?;
    assert_eq!(
        engine.save(part, &cs_same, Timestamp(2), cancel)?.unchanged,
        1
    );

    // File hash change -> changed.
    let mut row1_new_hash = row1;
    row1_new_hash.file_content = b"file-v1-updated";
    let mut hash_batch = FactBatch::new(&rs.schema);
    add_artifact(&mut hash_batch, rs, row1_new_hash)?;
    let mut cs_hash = ChangeSet::new(&rs.schema);
    cs_hash.record(&hash_batch, "hash changed")?;
    assert_eq!(
        engine.save(part, &cs_hash, Timestamp(3), cancel)?.changed,
        1
    );

    // File path change -> changed.
    let mut row1_new_path = row1_new_hash;
    row1_new_path.file_path = "a/c.txt";
    let mut path_batch = FactBatch::new(&rs.schema);
    add_artifact(&mut path_batch, rs, row1_new_path)?;
    let mut cs_path = ChangeSet::new(&rs.schema);
    cs_path.record(&path_batch, "path changed")?;
    assert_eq!(
        engine.save(part, &cs_path, Timestamp(4), cancel)?.changed,
        1
    );

    // Rescan keeping only row 1 retracts row 2.
    let mut rescan_batch = FactBatch::new(&rs.schema);
    add_artifact(&mut rescan_batch, rs, row1_new_path)?;
    let mut cs_rescan = ChangeSet::new(&rs.schema);
    cs_rescan.rescan(rs.kind, &rescan_batch, "rescan")?;
    let rescan_counts = engine.save(part, &cs_rescan, Timestamp(5), cancel)?;
    assert_eq!(rescan_counts.retracted, 1);
    assert_eq!(rescan_counts.unchanged, 1);

    // Explicit retract on row 1, then restore both.
    let mut retract_keys = FactBatch::new(&rs.schema);
    retract_keys.add(RowKind::Kind(rs.kind))?;
    retract_keys.set(rs.key_id, Value::Integer(1))?;
    let mut cs_retract = ChangeSet::new(&rs.schema);
    cs_retract.retract(&retract_keys, "manual retract")?;
    assert_eq!(
        engine
            .save(part, &cs_retract, Timestamp(6), cancel)?
            .retracted,
        1
    );

    let mut restore = FactBatch::new(&rs.schema);
    add_artifact(&mut restore, rs, row1)?;
    add_artifact(&mut restore, rs, row2)?;
    let mut cs_restore = ChangeSet::new(&rs.schema);
    cs_restore.record(&restore, "restore")?;
    assert_eq!(
        engine.save(part, &cs_restore, Timestamp(7), cancel)?.added,
        2
    );

    Ok(part)
}

fn verify_reopened_rows_and_filters(
    path: &str,
    rs: &RichSchema,
    part_id: facts_core::PartitionId,
    short_bytes: &[u8],
    long_text: &str,
    long_bytes: &[u8],
    cancel: &AtomicBool,
) -> TestResult {
    let db = SqliteDatabase::open(path, "", OpenMode::OpenExisting, 500)?;
    let mut engine = Engine::open(db, rs.schema.clone())?;
    assert!(!engine.needs_migration());
    let pk = partition_key(rs, "prod")?;
    let reopened_part = engine.open_partition(&pk, PartitionMode::Open)?;
    assert_eq!(reopened_part, part_id);

    let all = engine.current_page(reopened_part, rs.kind, None, None, 10, cancel)?;
    assert_eq!(all.facts.len(), 2);
    assert_eq!(all.next_after, None);

    assert_eq!(all.facts.get(0, rs.key_id), Some(Value::Integer(1)));
    assert_eq!(
        all.facts.get(0, rs.ts),
        Some(Value::Timestamp(Timestamp(1_700_000_000)))
    );
    assert_eq!(all.facts.get(0, rs.flag), Some(Value::Boolean(true)));
    assert_eq!(all.facts.get(0, rs.text_val), Some(Value::Text("short")));
    assert_eq!(
        all.facts.get(0, rs.bytes_val),
        Some(Value::Bytes(short_bytes))
    );
    assert_eq!(
        all.facts.get(0, rs.text_hash),
        Some(Value::Hash(Hash::of_bytes(b"hashed text payload")))
    );
    assert_eq!(
        all.facts.get(0, rs.bytes_fp),
        Some(Value::Fingerprint(fp(Value::Bytes(b"short-fp"))?))
    );
    assert_eq!(
        all.facts.get(0, rs.file),
        Some(Value::File {
            folder: Some("inputs"),
            path: "a/b.txt",
            meta: file_meta(12, 100, b"file-v1"),
        })
    );
    assert_eq!(all.facts.get(0, rs.opt_text), Some(Value::Text("present")));
    assert_eq!(
        all.facts.get(0, rs.opt_file),
        Some(Value::File {
            folder: None,
            path: "out/r1.bin",
            meta: file_meta(4, 200, b"out1"),
        })
    );

    assert_eq!(all.facts.get(1, rs.key_id), Some(Value::Integer(2)));
    assert_eq!(all.facts.get(1, rs.text_val), Some(Value::Text(long_text)));
    assert_eq!(
        all.facts.get(1, rs.bytes_val),
        Some(Value::Bytes(long_bytes))
    );
    assert_eq!(
        all.facts.get(1, rs.file),
        Some(Value::File {
            folder: None,
            path: "generated/out.dat",
            meta: file_meta(99, 300, b"file-v2"),
        })
    );
    assert_eq!(all.facts.get(1, rs.opt_text), Some(Value::Missing));
    assert_eq!(all.facts.get(1, rs.opt_file), Some(Value::Missing));

    verify_filters(
        &mut engine,
        reopened_part,
        rs,
        short_bytes,
        long_text,
        long_bytes,
        cancel,
    )
}

fn verify_filters(
    engine: &mut Engine<SqliteDatabase>,
    part: facts_core::PartitionId,
    rs: &RichSchema,
    short_bytes: &[u8],
    long_text: &str,
    long_bytes: &[u8],
    cancel: &AtomicBool,
) -> TestResult {
    let filters_row_1 = vec![
        Filter::Equals(rs.key_id, Some(fp(Value::Integer(1))?)),
        Filter::Equals(rs.ts, Some(fp(Value::Timestamp(Timestamp(1_700_000_000)))?)),
        Filter::Equals(rs.flag, Some(fp(Value::Boolean(true))?)),
        Filter::Equals(rs.text_val, Some(fp(Value::Text("short"))?)),
        Filter::Equals(rs.bytes_val, Some(fp(Value::Bytes(short_bytes))?)),
        Filter::Equals(
            rs.text_hash,
            Some(fp(Value::Hash(Hash::of_bytes(b"hashed text payload")))?),
        ),
        Filter::Equals(rs.bytes_fp, Some(fp(Value::Bytes(b"short-fp"))?)),
        Filter::Equals(rs.file, Some(fp(Value::Hash(Hash::of_bytes(b"file-v1")))?)),
        Filter::Equals(rs.opt_text, Some(fp(Value::Text("present"))?)),
        Filter::Equals(rs.opt_file, Some(fp(Value::Hash(Hash::of_bytes(b"out1")))?)),
    ];
    for filter in &filters_row_1 {
        let page = engine.current_page(part, rs.kind, Some(filter), None, 10, cancel)?;
        assert_eq!(page.facts.len(), 1);
        assert_eq!(page.facts.get(0, rs.key_id), Some(Value::Integer(1)));
    }

    let filters_row_2 = vec![
        Filter::Equals(rs.text_val, Some(fp(Value::Text(long_text))?)),
        Filter::Equals(rs.bytes_val, Some(fp(Value::Bytes(long_bytes))?)),
        Filter::Equals(rs.opt_text, None),
        Filter::Equals(rs.opt_file, None),
        Filter::And(
            Box::new(Filter::Equals(rs.flag, Some(fp(Value::Boolean(false))?))),
            Box::new(Filter::Equals(rs.opt_file, None)),
        ),
    ];
    for filter in &filters_row_2 {
        let page = engine.current_page(part, rs.kind, Some(filter), None, 10, cancel)?;
        assert_eq!(page.facts.len(), 1);
        assert_eq!(page.facts.get(0, rs.key_id), Some(Value::Integer(2)));
    }

    let or_filter = Filter::Or(
        Box::new(Filter::Equals(rs.key_id, Some(fp(Value::Integer(1))?))),
        Box::new(Filter::Equals(rs.opt_text, None)),
    );
    assert_eq!(
        engine
            .current_page(part, rs.kind, Some(&or_filter), None, 10, cancel)?
            .facts
            .len(),
        2
    );

    // Values that no stored value can equal are refused.
    for impossible in [
        Filter::Equals(rs.key_id, Fingerprint::from_bytes(&[1, 2, 3])),
        Filter::Equals(rs.ts, Fingerprint::from_bytes(&[1, 2, 3])),
        Filter::Equals(rs.flag, Fingerprint::from_bytes(&[2])),
    ] {
        assert!(matches!(
            engine.current_page(part, rs.kind, Some(&impossible), None, 10, cancel),
            Err(EngineError::Value(_))
        ));
    }
    Ok(())
}

#[test]
fn pagination_exact_multiple_and_cancellation() -> TestResult {
    init_sqlite()?;
    let SimpleSchema {
        schema,
        p_key,
        kind,
        id_prop,
        val_prop,
    } = open_simple_schema()?;
    let db = SqliteDatabase::open(":memory:", "", OpenMode::OpenOrCreate, 500)?;
    let mut engine = Engine::open(db, schema.clone())?;
    engine.migrate()?;

    let mut pk = FactBatch::new(&schema);
    pk.add(RowKind::PartitionKey)?;
    pk.set(p_key, Value::Text("paged"))?;
    let part = engine.open_partition(&pk, PartitionMode::Create)?;

    let cancel = AtomicBool::new(false);
    let mut batch = FactBatch::new(&schema);
    for id in 1_i64..=4 {
        batch.add(RowKind::Kind(kind))?;
        batch.set(id_prop, Value::Integer(id))?;
        batch.set(val_prop, Value::Text("v"))?;
    }
    let mut cs = ChangeSet::new(&schema);
    cs.record(&batch, "seed")?;
    engine.save(part, &cs, Timestamp(1), &cancel)?;

    let p1 = engine.current_page(part, kind, None, None, 2, &cancel)?;
    assert_eq!(p1.facts.len(), 2);
    assert_eq!(p1.facts.get(0, id_prop), Some(Value::Integer(1)));
    assert_eq!(p1.facts.get(1, id_prop), Some(Value::Integer(2)));
    let after = p1.next_after.ok_or("expected next_after after page 1")?;

    // Exact multiple: remaining 2 rows with max_rows = 2 must return next_after = None.
    let p2 = engine.current_page(part, kind, None, Some(after), 2, &cancel)?;
    assert_eq!(p2.facts.len(), 2);
    assert_eq!(p2.facts.get(0, id_prop), Some(Value::Integer(3)));
    assert_eq!(p2.facts.get(1, id_prop), Some(Value::Integer(4)));
    assert_eq!(p2.next_after, None);

    // Cancelled flag returns EngineError::Cancelled.
    let cancelled = AtomicBool::new(true);
    assert!(matches!(
        engine.current_page(part, kind, None, None, 2, &cancelled),
        Err(EngineError::Cancelled)
    ));

    Ok(())
}

fn seed_simple_db(
    label: &str,
    simple: &SimpleSchema,
) -> Result<(TempDbFile, facts_core::PartitionId), Box<dyn Error>> {
    let cancel = AtomicBool::new(false);
    let temp = TempDbFile::new(label);
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenOrCreate, 500)?;
    let mut engine = Engine::open(db, simple.schema.clone())?;
    engine.migrate()?;
    let mut pk = FactBatch::new(&simple.schema);
    pk.add(RowKind::PartitionKey)?;
    pk.set(simple.p_key, Value::Text("p"))?;
    let part = engine.open_partition(&pk, PartitionMode::Create)?;
    let mut batch = FactBatch::new(&simple.schema);
    batch.add(RowKind::Kind(simple.kind))?;
    batch.set(simple.id_prop, Value::Integer(42))?;
    batch.set(simple.val_prop, Value::Text("original"))?;
    let mut cs = ChangeSet::new(&simple.schema);
    cs.record(&batch, "seed")?;
    engine.save(part, &cs, Timestamp(10), &cancel)?;
    Ok((temp, part))
}

#[test]
fn tampering_triggers_damaged_error() -> TestResult {
    init_sqlite()?;
    let simple = open_simple_schema()?;
    let cancel = AtomicBool::new(false);

    // Tamper with property value.
    let (temp, part) = seed_simple_db("tamper_val", &simple)?;
    Connection::open(temp.path_str()?)?
        .execute("UPDATE facts_k0_versions SET p1 = 'hacked'", [])?;
    let mut engine = Engine::open(
        SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?,
        simple.schema.clone(),
    )?;
    assert!(matches!(
        engine.current_page(part, simple.kind, None, None, 10, &cancel),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Tamper with integrity hash.
    let (temp, part) = seed_simple_db("tamper_hash", &simple)?;
    Connection::open(temp.path_str()?)?
        .execute("UPDATE facts_k0_versions SET integrity = zeroblob(32)", [])?;
    let mut engine = Engine::open(
        SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?,
        simple.schema.clone(),
    )?;
    let mut batch = FactBatch::new(&simple.schema);
    batch.add(RowKind::Kind(simple.kind))?;
    batch.set(simple.id_prop, Value::Integer(42))?;
    batch.set(simple.val_prop, Value::Text("updated"))?;
    let mut cs = ChangeSet::new(&simple.schema);
    cs.record(&batch, "update")?;
    assert!(matches!(
        engine.save(part, &cs, Timestamp(20), &cancel),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Tamper with key_blob (both save and current_page must reject).
    let (temp, part) = seed_simple_db("tamper_key", &simple)?;
    Connection::open(temp.path_str()?)?
        .execute("UPDATE facts_k0_facts SET key_blob = zeroblob(9)", [])?;
    let mut engine = Engine::open(
        SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?,
        simple.schema.clone(),
    )?;
    assert!(matches!(
        engine.current_page(part, simple.kind, None, None, 10, &cancel),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));
    let mut cs = ChangeSet::new(&simple.schema);
    cs.rescan(simple.kind, &FactBatch::new(&simple.schema), "rescan")?;
    assert!(matches!(
        engine.save(part, &cs, Timestamp(20), &cancel),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Tamper with format_version.
    let (temp, _) = seed_simple_db("tamper_meta", &simple)?;
    Connection::open(temp.path_str()?)?.execute(
        "UPDATE facts_meta SET int_value = 99 WHERE key = 'format_version'",
        [],
    )?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone()),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Stray facts_* table without facts_meta.
    let temp = TempDbFile::new("stray_meta");
    Connection::open(temp.path_str()?)?
        .execute_batch("CREATE TABLE facts_kinds (position INTEGER PRIMARY KEY);")?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone()),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Dangling current_version_id must return Damaged instead of hiding the fact.
    let (temp, part) = seed_simple_db("dangling_ver", &simple)?;
    Connection::open(temp.path_str()?)?
        .execute("UPDATE facts_k0_facts SET current_version_id = 999999", [])?;
    let mut engine = Engine::open(
        SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?,
        simple.schema.clone(),
    )?;
    assert!(matches!(
        engine.current_page(part, simple.kind, None, None, 10, &cancel),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    verify_damaged_version_flags(&simple)?;
    verify_structure_and_file_damage(&simple)
}

#[test]
fn a_value_in_a_retracted_version_is_damage() -> TestResult {
    init_sqlite()?;
    let simple = open_simple_schema()?;
    let cancel = AtomicBool::new(false);
    let (temp, part) = seed_simple_db("retracted_value", &simple)?;
    let open_engine = || -> Result<_, Box<dyn Error>> {
        let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
        Ok(Engine::open(db, simple.schema.clone())?)
    };

    let mut rescan = ChangeSet::new(&simple.schema);
    rescan.rescan(simple.kind, &FactBatch::new(&simple.schema), "retract all")?;
    let counts = open_engine()?.save(part, &rescan, Timestamp(20), &cancel)?;
    assert_eq!(counts.retracted, 1);
    open_engine()?.save(part, &rescan, Timestamp(30), &cancel)?;

    let conn = Connection::open(temp.path_str()?)?;
    for foreign_value in ["p0 = 42", "p1 = 'foreign', p1_fp = CAST('foreign' AS BLOB)"] {
        conn.execute_batch(&format!(
            "UPDATE facts_k0_versions SET p0 = NULL, p1 = NULL, p1_fp = NULL WHERE retracted = 1;
             UPDATE facts_k0_versions SET {foreign_value} WHERE retracted = 1;"
        ))?;
        assert!(matches!(
            open_engine()?.save(part, &rescan, Timestamp(40), &cancel),
            Err(EngineError::Database(DatabaseError::Damaged { .. }))
        ));
    }
    Ok(())
}

fn verify_damaged_version_flags(simple: &SimpleSchema) -> TestResult {
    let cancel = AtomicBool::new(false);
    // NULL current_version_id must return Damaged instead of hiding the fact.
    let (temp, part) = seed_simple_db("null_ver", simple)?;
    Connection::open(temp.path_str()?)?
        .execute("UPDATE facts_k0_facts SET current_version_id = NULL", [])?;
    let mut engine = Engine::open(
        SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?,
        simple.schema.clone(),
    )?;
    assert!(matches!(
        engine.current_page(part, simple.kind, None, None, 10, &cancel),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // An invalid retracted flag (2 and NULL) must return Damaged in current_page.
    let (temp, part) = seed_simple_db("bad_retracted_2", simple)?;
    Connection::open(temp.path_str()?)?
        .execute("UPDATE facts_k0_versions SET retracted = 2", [])?;
    let mut engine = Engine::open(
        SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?,
        simple.schema.clone(),
    )?;
    assert!(matches!(
        engine.current_page(part, simple.kind, None, None, 10, &cancel),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    let (temp, part) = seed_simple_db("bad_retracted_null", simple)?;
    {
        let conn = Connection::open(temp.path_str()?)?;
        conn.execute_batch(
            "PRAGMA foreign_keys = OFF;
             DROP VIEW facts_k0_current;
             DROP INDEX facts_idx_k0_versions_fact;
             CREATE TABLE facts_k0_versions_tmp (
                 version_id INTEGER PRIMARY KEY,
                 fact_id INTEGER NOT NULL REFERENCES facts_k0_facts(fact_id),
                 partition_id INTEGER NOT NULL REFERENCES facts_partitions(partition_id),
                 retracted INTEGER,
                 note TEXT NOT NULL,
                 recorded_at INTEGER NOT NULL,
                 integrity BLOB NOT NULL,
                 p0 INTEGER,
                 p1 TEXT,
                 p1_fp BLOB
             );
             INSERT INTO facts_k0_versions_tmp SELECT * FROM facts_k0_versions;
             UPDATE facts_k0_versions_tmp SET retracted = NULL;
             DROP TABLE facts_k0_versions;
             ALTER TABLE facts_k0_versions_tmp RENAME TO facts_k0_versions;
             CREATE INDEX facts_idx_k0_versions_fact ON facts_k0_versions(fact_id);
             CREATE VIEW facts_k0_current AS
                 SELECT f.partition_id AS _partition_id, f.fact_id AS _fact_id, v.*
                 FROM facts_k0_facts f
                 JOIN facts_k0_versions v ON v.version_id = f.current_version_id
                 WHERE v.retracted = 0;",
        )?;
    }
    let mut engine = Engine::open(
        SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?,
        simple.schema.clone(),
    )?;
    assert!(matches!(
        engine.current_page(part, simple.kind, None, None, 10, &cancel),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));
    Ok(())
}

fn verify_structure_and_file_damage(simple: &SimpleSchema) -> TestResult {
    let (temp, _) = seed_simple_db("missing_idx", simple)?;
    Connection::open(temp.path_str()?)?.execute("DROP INDEX facts_idx_k0_facts_part_key", [])?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone()),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Renamed property column must fail Engine::open with Damaged.
    let (temp, _) = seed_simple_db("renamed_col", simple)?;
    Connection::open(temp.path_str()?)?.execute(
        "ALTER TABLE facts_k0_versions RENAME COLUMN p1 TO p1_gone",
        [],
    )?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone()),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Extra column on metadata or kind table must fail with Damaged.
    let (temp, _) = seed_simple_db("extra_col", simple)?;
    Connection::open(temp.path_str()?)?
        .execute("ALTER TABLE facts_meta ADD COLUMN bogus TEXT", [])?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone()),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Changed column type must fail with Damaged.
    let (temp, _) = seed_simple_db("bad_col_type", simple)?;
    Connection::open(temp.path_str()?)?.execute_batch(
        "CREATE TABLE facts_partitions_tmp (partition_id INTEGER PRIMARY KEY, key_blob TEXT NOT NULL UNIQUE);
         DROP TABLE facts_partitions;
         ALTER TABLE facts_partitions_tmp RENAME TO facts_partitions;",
    )?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone()),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Stray facts_* object must fail with Damaged, while non-facts_ user table is allowed.
    let (temp, _) = seed_simple_db("stray_facts_obj", simple)?;
    Connection::open(temp.path_str()?)?.execute_batch("CREATE TABLE facts_stray (id INTEGER);")?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone()),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    let (temp, _) = seed_simple_db("user_table_ok", simple)?;
    Connection::open(temp.path_str()?)?.execute_batch(
        "CREATE TABLE user_notes (id INTEGER PRIMARY KEY, body TEXT);
         CREATE INDEX user_idx_p0 ON facts_k0_versions(p0);",
    )?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    let engine = Engine::open(db, simple.schema.clone())?;
    assert!(!engine.needs_migration());

    // Wrong metadata column value type maps to Damaged.
    let (temp, _) = seed_simple_db("bad_meta_type", simple)?;
    Connection::open(temp.path_str()?)?.execute(
        "UPDATE facts_meta SET int_value = 'not-an-int' WHERE key = 'next_id'",
        [],
    )?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone()),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Garbage non-SQLite file maps to Damaged.
    let temp = TempDbFile::new("garbage_file");
    std::fs::write(&temp.path, b"this is definitely not a sqlite database")?;
    let err = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500);
    assert!(matches!(err, Err(DatabaseError::Damaged { .. })));

    verify_round2_structure_damage(simple)
}

fn verify_round2_structure_damage(simple: &SimpleSchema) -> TestResult {
    // Keyless kind in metadata maps to Damaged.
    let (temp, _) = seed_simple_db("keyless_kind", simple)?;
    Connection::open(temp.path_str()?)?.execute(
        "UPDATE facts_properties SET role = 1 WHERE kind_position = 0 AND position = 0",
        [],
    )?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone()),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Case-insensitive stray FACTS_* object fails with Damaged.
    let (temp, _) = seed_simple_db("stray_upper_facts", simple)?;
    Connection::open(temp.path_str()?)?.execute_batch("CREATE TABLE FACTS_STRAY (id INTEGER);")?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone()),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Hidden/virtual generated column is caught via PRAGMA table_xinfo.
    let (temp, _) = seed_simple_db("generated_col", simple)?;
    Connection::open(temp.path_str()?)?.execute(
        "ALTER TABLE facts_meta ADD COLUMN bogus INTEGER GENERATED ALWAYS AS (1) VIRTUAL",
        [],
    )?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone()),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Tampered view SQL fails with Damaged even when view columns match.
    let (temp, _) = seed_simple_db("tampered_view", simple)?;
    Connection::open(temp.path_str()?)?.execute_batch(
        "DROP VIEW facts_k0_current;
         CREATE VIEW facts_k0_current AS
             SELECT f.partition_id AS _partition_id, f.fact_id AS _fact_id, v.*
             FROM facts_k0_facts f
             JOIN facts_k0_versions v ON v.version_id = f.current_version_id
             WHERE 1 = 0;",
    )?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone()),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Partial unique index fails with Damaged.
    let (temp, _) = seed_simple_db("partial_idx", simple)?;
    Connection::open(temp.path_str()?)?.execute_batch(
        "DROP INDEX facts_idx_k0_facts_part_key;
         CREATE UNIQUE INDEX facts_idx_k0_facts_part_key
             ON facts_k0_facts(partition_id, key_blob) WHERE fact_id > 0;",
    )?;
    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone()),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    Ok(())
}

struct ReorderedSchema {
    schema: Arc<Schema>,
    p_env: PropertyId,
    p_year: PropertyId,
    k_doc: KindId,
    d_k1: PropertyId,
    d_k2: PropertyId,
    d_val: PropertyId,
    k_note: KindId,
    n_id: PropertyId,
}

fn build_sqlite_reorder_pair() -> Result<(ReorderedSchema, ReorderedSchema), Box<dyn Error>> {
    Ok((
        build_one_reorder_schema(false)?,
        build_one_reorder_schema(true)?,
    ))
}

fn build_one_reorder_schema(reordered: bool) -> Result<ReorderedSchema, Box<dyn Error>> {
    use PropertyRole::{Key, Required};
    use PropertyType::{Integer, Text};

    let mut schema = Schema::default();
    let folders = if reordered {
        ["beta", "alpha"]
    } else {
        ["alpha", "beta"]
    };
    for name in folders {
        schema.add_input_folder(name)?;
    }
    let (p_env, p_year) = if reordered {
        let y = schema.add_partition_property(prop("year", Integer, Keep::Value, Key))?;
        let e = schema.add_partition_property(prop("env", Text, Keep::Value, Key))?;
        (e, y)
    } else {
        let e = schema.add_partition_property(prop("env", Text, Keep::Value, Key))?;
        let y = schema.add_partition_property(prop("year", Integer, Keep::Value, Key))?;
        (e, y)
    };
    let (k_note, n_id, k_doc, d_k1, d_k2, d_val) = if reordered {
        let k_doc = schema.add_kind("doc")?;
        let d_val = add_prop(&mut schema, k_doc, "val", Text, Keep::Value, Required)?;
        let d_k2 = add_prop(&mut schema, k_doc, "k2", Integer, Keep::Value, Key)?;
        let d_k1 = add_prop(&mut schema, k_doc, "k1", Text, Keep::Value, Key)?;
        let k_note = schema.add_kind("note")?;
        let n_id = add_prop(&mut schema, k_note, "id", Integer, Keep::Value, Key)?;
        (k_note, n_id, k_doc, d_k1, d_k2, d_val)
    } else {
        let k_note = schema.add_kind("note")?;
        let n_id = add_prop(&mut schema, k_note, "id", Integer, Keep::Value, Key)?;
        let k_doc = schema.add_kind("doc")?;
        let d_k1 = add_prop(&mut schema, k_doc, "k1", Text, Keep::Value, Key)?;
        let d_val = add_prop(&mut schema, k_doc, "val", Text, Keep::Value, Required)?;
        let d_k2 = add_prop(&mut schema, k_doc, "k2", Integer, Keep::Value, Key)?;
        (k_note, n_id, k_doc, d_k1, d_k2, d_val)
    };
    Ok(ReorderedSchema {
        schema: Arc::new(schema),
        p_env,
        p_year,
        k_doc,
        d_k1,
        d_k2,
        d_val,
        k_note,
        n_id,
    })
}

#[test]
fn reopen_sqlite_with_reordered_schema_needs_no_migration() -> TestResult {
    init_sqlite()?;
    let temp = TempDbFile::new("reordered_e2e");
    let cancel = AtomicBool::new(false);
    let (original, reordered) = build_sqlite_reorder_pair()?;

    {
        let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenOrCreate, 500)?;
        let mut engine = Engine::open(db, original.schema.clone())?;
        engine.migrate()?;
        let mut pk = FactBatch::new(&original.schema);
        pk.add(RowKind::PartitionKey)?;
        pk.set(original.p_env, Value::Text("prod"))?;
        pk.set(original.p_year, Value::Integer(2026))?;
        let part = engine.open_partition(&pk, PartitionMode::Create)?;
        let mut batch = FactBatch::new(&original.schema);
        batch.add(RowKind::Kind(original.k_doc))?;
        batch.set(original.d_k1, Value::Text("a"))?;
        batch.set(original.d_val, Value::Text("first"))?;
        batch.set(original.d_k2, Value::Integer(1))?;
        batch.add(RowKind::Kind(original.k_note))?;
        batch.set(original.n_id, Value::Integer(99))?;
        let mut cs = ChangeSet::new(&original.schema);
        cs.record(&batch, "seed")?;
        engine.save(part, &cs, Timestamp(1), &cancel)?;
    }

    let db = SqliteDatabase::open(temp.path_str()?, "", OpenMode::OpenExisting, 500)?;
    let mut engine = Engine::open(db, reordered.schema.clone())?;
    assert!(!engine.needs_migration());
    let mut rpk = FactBatch::new(&reordered.schema);
    rpk.add(RowKind::PartitionKey)?;
    rpk.set(reordered.p_year, Value::Integer(2026))?;
    rpk.set(reordered.p_env, Value::Text("prod"))?;
    let part = engine.open_partition(&rpk, PartitionMode::Open)?;

    let filter = Filter::Equals(reordered.d_val, Some(fp(Value::Text("first"))?));
    let page = engine.current_page(part, reordered.k_doc, Some(&filter), None, 10, &cancel)?;
    assert_eq!(page.facts.len(), 1);
    assert_eq!(page.facts.get(0, reordered.d_k1), Some(Value::Text("a")));
    assert_eq!(page.facts.get(0, reordered.d_k2), Some(Value::Integer(1)));
    assert_eq!(
        page.facts.get(0, reordered.d_val),
        Some(Value::Text("first"))
    );

    let notes = engine.current_page(part, reordered.k_note, None, None, 10, &cancel)?;
    assert_eq!(notes.facts.len(), 1);
    assert_eq!(notes.facts.get(0, reordered.n_id), Some(Value::Integer(99)));

    // Update and rescan via reordered schema.
    let mut upd = FactBatch::new(&reordered.schema);
    upd.add(RowKind::Kind(reordered.k_doc))?;
    upd.set(reordered.d_k1, Value::Text("a"))?;
    upd.set(reordered.d_k2, Value::Integer(1))?;
    upd.set(reordered.d_val, Value::Text("second"))?;
    let mut cs = ChangeSet::new(&reordered.schema);
    cs.rescan(reordered.k_doc, &upd, "rescan")?;
    assert_eq!(engine.save(part, &cs, Timestamp(2), &cancel)?.changed, 1);

    let after = engine.current_page(part, reordered.k_doc, None, None, 10, &cancel)?;
    assert_eq!(after.facts.len(), 1);
    assert_eq!(
        after.facts.get(0, reordered.d_val),
        Some(Value::Text("second"))
    );
    Ok(())
}

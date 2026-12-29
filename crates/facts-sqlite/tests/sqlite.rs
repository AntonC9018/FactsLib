//! End-to-end integration tests for `SqliteDatabase` with `Engine`.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use facts_core::{
    ChangeCounts, ChangeSet, Database, DatabaseError, Engine, EngineError, FactBatch, FileOrigin,
    Filter, Fingerprint, Hash, Keep, KindId, PartitionMode, PropertyId, PropertyRole, PropertyType,
    RelativePath, RowKind, Schema, Timestamp, Value,
};
use facts_sqlite::{OpenMode, OpenOptions, SqliteDatabase};
use facts_test_support::{TempDbFile, file_meta, fp, init_sqlite, prop};
use rusqlite::Connection;

type TestResult = Result<(), Box<dyn Error>>;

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
    file_folder: &'a str,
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
            origin: FileOrigin::InputFolder(row.file_folder),
            path: RelativePath::new(row.file_path)?,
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
                origin: FileOrigin::InputFolder("inputs"),
                path: RelativePath::new(path)?,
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

fn open_options(path: &str, mode: OpenMode) -> OpenOptions<'_> {
    OpenOptions {
        path,
        password: "",
        vfs: None,
        mode,
        busy_timeout: Duration::from_millis(500),
    }
}

fn open_database(path: &str, mode: OpenMode) -> Result<SqliteDatabase, DatabaseError> {
    SqliteDatabase::open(&open_options(path, mode))
}

#[test]
fn a_wait_for_a_lock_ends_once_it_is_stopped_or_the_timeout_has_passed() -> TestResult {
    init_sqlite()?;
    let temp = TempDbFile::new("lock_wait");
    let path = temp.path_str()?;
    let stopped = Arc::new(AtomicBool::new(false));
    let open = |busy_timeout| -> Result<SqliteDatabase, DatabaseError> {
        let mut db = SqliteDatabase::open(&OpenOptions {
            busy_timeout,
            ..open_options(path, OpenMode::OpenOrCreate)
        })?;
        let stopped = Arc::clone(&stopped);
        db.stop_waiting_if(move || stopped.load(Ordering::Acquire))?;
        Ok(db)
    };
    let timeout = Duration::from_millis(100);
    let mut impatient = open(timeout)?;
    let mut patient = open(Duration::from_secs(60))?;
    let other = Connection::open(path)?;
    other.execute_batch("BEGIN IMMEDIATE")?;

    let started = Instant::now();
    assert!(matches!(impatient.begin(), Err(DatabaseError::Busy)));
    assert!(started.elapsed() >= timeout);

    thread::scope(|scope| {
        let waiting = scope.spawn(|| patient.begin());
        thread::sleep(Duration::from_millis(50));
        assert!(!waiting.is_finished());
        let stopped_at = Instant::now();
        stopped.store(true, Ordering::Release);
        assert!(matches!(waiting.join(), Ok(Err(DatabaseError::Busy))));
        // It takes about 25 ms. The rest is for a slow computer.
        assert!(stopped_at.elapsed() < Duration::from_secs(2));
    });

    // The next wait still gets the lock once it is free.
    stopped.store(false, Ordering::Release);
    thread::scope(|scope| -> TestResult {
        let waiting = scope.spawn(|| patient.begin());
        thread::sleep(Duration::from_millis(50));
        other.execute_batch("ROLLBACK")?;
        assert!(matches!(waiting.join(), Ok(Ok(()))));
        Ok(())
    })?;
    patient.roll_back()?;
    Ok(())
}

#[test]
fn open_refuses_options_it_cannot_use() -> TestResult {
    init_sqlite()?;
    let temp = TempDbFile::new("missing");
    let path = temp.path_str()?;
    let options = open_options(path, OpenMode::OpenOrCreate);
    let max_timeout = Duration::from_millis(u64::from(i32::MAX.unsigned_abs()));

    let refused = [
        OpenOptions {
            path: "",
            ..options
        },
        OpenOptions {
            path: "bad\0path.db",
            ..options
        },
        OpenOptions {
            password: "secret",
            ..options
        },
        OpenOptions {
            mode: OpenMode::OpenExisting,
            ..options
        },
        OpenOptions {
            busy_timeout: max_timeout.saturating_add(Duration::from_nanos(1)),
            ..options
        },
        OpenOptions {
            busy_timeout: Duration::from_millis(1 << 31),
            ..options
        },
        OpenOptions {
            busy_timeout: Duration::MAX,
            ..options
        },
        OpenOptions {
            vfs: Some("mem\0db"),
            ..options
        },
        OpenOptions {
            vfs: Some(""),
            ..options
        },
        OpenOptions {
            vfs: Some("missing-vfs"),
            ..options
        },
    ];
    for options in refused {
        let result = SqliteDatabase::open(&options);
        let Err(DatabaseError::Failed { code, message }) = result else {
            return Err(format!("expected DatabaseError::Failed, got {result:?}").into());
        };
        assert!(!message.contains("secret"));
        if options.vfs == Some("missing-vfs") {
            assert_ne!(code, 0);
            assert!(message.contains("missing-vfs"), "{message}");
        }
        assert!(!Path::new(path).exists());
    }
    Ok(())
}

#[test]
fn open_uses_the_given_vfs() -> TestResult {
    init_sqlite()?;
    let temp = TempDbFile::new("memdb");
    let path = temp.path_str()?;
    let options = OpenOptions {
        vfs: Some("memdb"),
        ..open_options(path, OpenMode::OpenOrCreate)
    };

    Engine::open(
        SqliteDatabase::open(&options)?,
        open_simple_schema()?.schema,
        None,
    )?;

    assert!(!Path::new(path).exists());

    // Without a slash, only its own connection can use the database.
    let private = OpenOptions {
        path: "private.db",
        ..options
    };
    assert_eq!(SqliteDatabase::open(&private)?.engine_folder(), None);
    Ok(())
}

#[cfg(unix)]
#[test]
fn open_works_with_a_vfs_without_wal_or_shared_memory() -> TestResult {
    init_sqlite()?;
    let temp = TempDbFile::new("dotfile");
    let path = temp.path_str()?;
    let simple = open_simple_schema()?;
    let options = OpenOptions {
        vfs: Some("unix-dotfile"),
        ..open_options(path, OpenMode::OpenOrCreate)
    };

    let mut engine = Engine::open(
        SqliteDatabase::open(&options)?,
        Arc::clone(&simple.schema),
        None,
    )?;
    let mut key = FactBatch::new(&simple.schema);
    key.add(RowKind::PartitionKey)?;
    key.set(simple.p_key, Value::Text("p"))?;
    let partition = engine.open_partition(&key, PartitionMode::Create)?;
    let mut facts = FactBatch::new(&simple.schema);
    facts.add(RowKind::Kind(simple.kind))?;
    facts.set(simple.id_prop, Value::Integer(7))?;
    facts.set(simple.val_prop, Value::Text("ok"))?;
    let mut changes = ChangeSet::new(&simple.schema);
    changes.record(&facts, "dotfile")?;
    engine.save(partition, &changes, Timestamp(1), &AtomicBool::new(false))?;
    drop(engine);

    let reopened = Engine::open(
        SqliteDatabase::open(&OpenOptions {
            mode: OpenMode::OpenExisting,
            ..options
        })?,
        Arc::clone(&simple.schema),
        None,
    )?;
    assert!(reopened.need().is_none());
    assert!(!Path::new(&format!("{path}-wal")).exists());
    assert!(!Path::new(&format!("{path}-shm")).exists());
    Ok(())
}

#[test]
fn migration_and_refusal_on_changed_schema() -> TestResult {
    init_sqlite()?;
    let temp = TempDbFile::new("migration");

    let simple = open_simple_schema()?;
    {
        let db = open_database(temp.path_str()?, OpenMode::OpenOrCreate)?;
        let engine = Engine::open(db, simple.schema.clone(), None)?;
        assert!(engine.need().is_none());
    }

    // Reopening with the same schema needs no migration.
    {
        let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
        let engine = Engine::open(db, simple.schema.clone(), None)?;
        assert!(engine.need().is_none());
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
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    let mut engine = Engine::open(db, Arc::new(schema_v2), None)?;
    assert_eq!(engine.need(), Some(facts_core::Need::Migration));
    assert!(matches!(
        engine.migrate(),
        Err(EngineError::MigrationRefused(_))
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
    let db = open_database(":memory:", OpenMode::OpenOrCreate)?;
    let mut engine = Engine::open(db, schema.clone(), None)?;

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
        file_folder: "inputs",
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
        file_folder: "inputs",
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
        let db = open_database(path, OpenMode::OpenExisting)?;
        let mut engine = Engine::open(db, rs.schema.clone(), None)?;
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
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    let mut engine = Engine::open(db, simple.schema.clone(), None)?;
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
    let db = open_database(path, OpenMode::OpenOrCreate)?;
    let mut engine = Engine::open(db, rs.schema.clone(), None)?;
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
            ..ChangeCounts::default()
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
    let db = open_database(path, OpenMode::OpenExisting)?;
    let mut engine = Engine::open(db, rs.schema.clone(), None)?;
    assert!(engine.need().is_none());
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
            origin: FileOrigin::InputFolder("inputs"),
            path: RelativePath::new("a/b.txt")?,
            meta: file_meta(12, 100, b"file-v1"),
        })
    );
    assert_eq!(all.facts.get(0, rs.opt_text), Some(Value::Text("present")));
    assert_eq!(
        all.facts.get(0, rs.opt_file),
        Some(Value::File {
            origin: FileOrigin::InputFolder("inputs"),
            path: RelativePath::new("out/r1.bin")?,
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
            origin: FileOrigin::InputFolder("inputs"),
            path: RelativePath::new("generated/out.dat")?,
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
    verify_combined_filters(engine, part, rs, long_text, cancel)
}

fn verify_combined_filters(
    engine: &mut Engine<SqliteDatabase>,
    part: facts_core::PartitionId,
    rs: &RichSchema,
    long_text: &str,
    cancel: &AtomicBool,
) -> TestResult {
    // Several values of two properties, a missing value and an `And`, in one filter.
    let equals =
        |property, value| Ok::<_, Box<dyn Error>>(Filter::Equals(property, Some(fp(value)?)));
    let or = |left, right| Filter::Or(Box::new(left), Box::new(right));
    let none = or(
        or(
            equals(rs.key_id, Value::Integer(7))?,
            equals(rs.text_val, Value::Text("no such text"))?,
        ),
        or(
            equals(rs.key_id, Value::Integer(8))?,
            Filter::And(
                Box::new(equals(rs.key_id, Value::Integer(1))?),
                Box::new(Filter::Equals(rs.opt_text, None)),
            ),
        ),
    );
    let keys_found = |engine: &mut Engine<SqliteDatabase>, filter: &Filter| {
        let page = engine.current_page(part, rs.kind, Some(filter), None, 10, cancel)?;
        (0..page.facts.len())
            .map(|row| match page.facts.get(row, rs.key_id) {
                Some(Value::Integer(key)) => Ok(key),
                other => Err(format!("unexpected key {other:?}").into()),
            })
            .collect::<Result<Vec<_>, Box<dyn Error>>>()
    };
    let first = or(none.clone(), equals(rs.key_id, Value::Integer(1))?);
    let second = or(equals(rs.text_val, Value::Text(long_text))?, none.clone());
    assert_eq!(keys_found(engine, &none)?, []);
    assert_eq!(keys_found(engine, &first)?, [1]);
    assert_eq!(keys_found(engine, &second)?, [2]);
    assert_eq!(keys_found(engine, &or(first, second))?, [1, 2]);

    // A property without a value differs from every value.
    let not = |filter| Filter::Not(Box::new(filter));
    let present = equals(rs.opt_text, Value::Text("present"))?;
    let is_missing = Filter::Equals(rs.opt_text, None);
    for (filter, expected) in [
        (not(present.clone()), &[2][..]),
        (not(not(present.clone())), &[1]),
        (not(is_missing.clone()), &[1]),
        (not(Filter::Equals(rs.opt_file, None)), &[1]),
        (not(equals(rs.text_val, Value::Text(long_text))?), &[1]),
        (not(or(present.clone(), is_missing.clone())), &[]),
        (
            not(Filter::And(Box::new(present), Box::new(is_missing))),
            &[1, 2],
        ),
        (not(none), &[1, 2]),
    ] {
        assert_eq!(keys_found(engine, &filter)?, expected, "{filter:?}");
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
    let db = open_database(":memory:", OpenMode::OpenOrCreate)?;
    let mut engine = Engine::open(db, schema.clone(), None)?;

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
    let db = open_database(temp.path_str()?, OpenMode::OpenOrCreate)?;
    let mut engine = Engine::open(db, simple.schema.clone(), None)?;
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

/// Declares `doc` with the given properties. All are keys except `size` and `author`.
fn doc_schema(partition_key: &[&str], doc: &[&str]) -> Result<Arc<Schema>, Box<dyn Error>> {
    use PropertyRole::{Key, Optional, Required};
    let mut schema = Schema::default();
    for name in partition_key {
        schema.add_partition_property(prop(name, PropertyType::Integer, Keep::Value, Key))?;
    }
    let kind = schema.add_kind("doc")?;
    for name in doc {
        let role = match *name {
            "size" => Required,
            "author" => Optional,
            _ => Key,
        };
        add_prop(
            &mut schema,
            kind,
            name,
            PropertyType::Integer,
            Keep::Value,
            role,
        )?;
    }
    Ok(Arc::new(schema))
}

/// What a migration will do for a property added at the end, or for another order of the partition
/// key's properties, must not need a change of any stored fact.
#[test]
fn facts_stay_valid_after_a_migration_that_does_not_move_their_values() -> TestResult {
    const DOC: KindId = KindId(0);
    init_sqlite()?;
    let cancel = AtomicBool::new(false);
    let temp = TempDbFile::new("renamed_columns");
    let open = |schema: &Arc<Schema>, mode| -> Result<_, Box<dyn Error>> {
        let db = open_database(temp.path_str()?, mode)?;
        Ok(Engine::open(db, Arc::clone(schema), None)?)
    };
    let batch_of = |schema: &Arc<Schema>, kind, values: &[(u32, i64)]| {
        let mut batch = FactBatch::new(schema);
        batch.add(kind)?;
        for &(property, value) in values {
            batch.set(PropertyId(property), Value::Integer(value))?;
        }
        Ok::<_, Box<dyn Error>>(batch)
    };

    let old = doc_schema(&["year", "env"], &["path", "size", "folder"])?;
    let mut engine = open(&old, OpenMode::OpenOrCreate)?;
    let key = batch_of(&old, RowKind::PartitionKey, &[(0, 2026), (1, 5)])?;
    let part = engine.open_partition(&key, PartitionMode::Create)?;
    let mut changes = ChangeSet::new(&old);
    let fact = batch_of(&old, RowKind::Kind(DOC), &[(0, 1), (1, 2), (2, 3)])?;
    changes.record(&fact, "old")?;
    engine.save(part, &changes, Timestamp(1), &cancel)?;
    drop(engine);

    // `author` is added at the end. The partition key changes from year, env to env, year.
    Connection::open(temp.path_str()?)?.execute_batch(
        "ALTER TABLE facts_k0_versions ADD COLUMN p3 INTEGER;
         ALTER TABLE facts_partitions RENAME COLUMN p0 TO moved;
         ALTER TABLE facts_partitions RENAME COLUMN p1 TO p0;
         ALTER TABLE facts_partitions RENAME COLUMN moved TO p1;
         DELETE FROM facts_properties;
         DELETE FROM facts_partition_properties;",
    )?;
    let new = doc_schema(&["env", "year"], &["path", "size", "folder", "author"])?;
    let template = TempDbFile::new("renamed_columns_template");
    let db = open_database(template.path_str()?, OpenMode::OpenOrCreate)?;
    Engine::open(db, Arc::clone(&new), None)?;
    let conn = Connection::open(temp.path_str()?)?;
    conn.execute("ATTACH ?1 AS template", [template.path_str()?])?;
    conn.execute_batch(
        "INSERT INTO main.facts_properties SELECT * FROM template.facts_properties;
         INSERT INTO main.facts_partition_properties
         SELECT * FROM template.facts_partition_properties;",
    )?;
    drop(conn);

    let mut engine = open(&new, OpenMode::OpenExisting)?;
    assert!(engine.need().is_none());
    let key = batch_of(&new, RowKind::PartitionKey, &[(0, 5), (1, 2026)])?;
    assert_eq!(engine.open_partition(&key, PartitionMode::Open)?, part);
    let page = engine.current_page(part, DOC, None, None, 10, &cancel)?;
    assert_eq!(page.facts.len(), 1);
    let values = [0, 1, 2, 3].map(|property| page.facts.get(0, PropertyId(property)));
    assert_eq!(
        values,
        [
            Some(Value::Integer(1)),
            Some(Value::Integer(2)),
            Some(Value::Integer(3)),
            Some(Value::Missing),
        ]
    );

    // The fact is found by its key.
    let mut changes = ChangeSet::new(&new);
    let same = batch_of(&new, RowKind::Kind(DOC), &[(0, 1), (1, 2), (2, 3)])?;
    changes.record(&same, "same")?;
    let counts = engine.save(part, &changes, Timestamp(2), &cancel)?;
    assert_eq!(counts.unchanged, 1);
    Ok(())
}

#[test]
fn a_database_without_a_partition_key_has_one_partition() -> TestResult {
    init_sqlite()?;
    let temp = TempDbFile::new("no_partition_key");
    let schema = doc_schema(&[], &["path", "size"])?;
    let mut key = FactBatch::new(&schema);
    key.add(RowKind::PartitionKey)?;
    let open = |mode| -> Result<_, Box<dyn Error>> {
        let db = open_database(temp.path_str()?, mode)?;
        Ok(Engine::open(db, Arc::clone(&schema), None)?)
    };

    let mut engine = open(OpenMode::OpenOrCreate)?;
    let part = engine.open_partition(&key, PartitionMode::Create)?;
    assert!(matches!(
        engine.open_partition(&key, PartitionMode::Create),
        Err(EngineError::PartitionExists)
    ));
    drop(engine);
    let mut engine = open(OpenMode::OpenExisting)?;
    assert_eq!(engine.open_partition(&key, PartitionMode::Open)?, part);

    Connection::open(temp.path_str()?)?.execute(
        "INSERT INTO facts_partitions (partition_id) VALUES (99)",
        [],
    )?;
    assert!(matches!(
        engine.open_partition(&key, PartitionMode::Open),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));
    Ok(())
}

#[test]
fn tampering_triggers_damaged_error() -> TestResult {
    init_sqlite()?;
    let simple = open_simple_schema()?;
    let cancel = AtomicBool::new(false);

    // Tamper with a property value, and with the job that made the fact.
    for (name, change) in [
        ("tamper_val", "p1 = 'hacked'"),
        ("tamper_job", "made_by_rule = 0"),
        (
            "tamper_whole_job",
            "attempt_id = 1, made_by_rule = 0, made_by_anchor_id = 1",
        ),
    ] {
        let (temp, part) = seed_simple_db(name, &simple)?;
        let conn = Connection::open(temp.path_str()?)?;
        conn.pragma_update(None, "foreign_keys", false)?;
        conn.execute(&format!("UPDATE facts_k0_versions SET {change}"), [])?;
        let mut engine = Engine::open(
            open_database(temp.path_str()?, OpenMode::OpenExisting)?,
            simple.schema.clone(),
            None,
        )?;
        assert!(matches!(
            engine.current_page(part, simple.kind, None, None, 10, &cancel),
            Err(EngineError::Database(DatabaseError::Damaged { .. }))
        ));
    }

    // Tamper with integrity hash.
    let (temp, part) = seed_simple_db("tamper_hash", &simple)?;
    Connection::open(temp.path_str()?)?
        .execute("UPDATE facts_k0_versions SET integrity = zeroblob(32)", [])?;
    let mut engine = Engine::open(
        open_database(temp.path_str()?, OpenMode::OpenExisting)?,
        simple.schema.clone(),
        None,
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

    // Tamper with the key (both save and current_page must reject).
    let (temp, part) = seed_simple_db("tamper_key", &simple)?;
    Connection::open(temp.path_str()?)?.execute("UPDATE facts_k0_facts SET p0 = 9", [])?;
    let mut engine = Engine::open(
        open_database(temp.path_str()?, OpenMode::OpenExisting)?,
        simple.schema.clone(),
        None,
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
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone(), None),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Stray facts_* table without facts_meta.
    let temp = TempDbFile::new("stray_meta");
    Connection::open(temp.path_str()?)?
        .execute_batch("CREATE TABLE facts_kinds (position INTEGER PRIMARY KEY);")?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone(), None),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // A fact whose version is not marked must return Damaged instead of being hidden.
    let (temp, part) = seed_simple_db("unmarked_ver", &simple)?;
    Connection::open(temp.path_str()?)?
        .execute("UPDATE facts_k0_versions SET is_current = 0", [])?;
    let mut engine = Engine::open(
        open_database(temp.path_str()?, OpenMode::OpenExisting)?,
        simple.schema.clone(),
        None,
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
        let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
        Ok(Engine::open(db, simple.schema.clone(), None)?)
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
    // A missing version must return Damaged instead of hiding the fact.
    let (temp, part) = seed_simple_db("missing_ver", simple)?;
    Connection::open(temp.path_str()?)?.execute("DELETE FROM facts_k0_versions", [])?;
    let mut engine = Engine::open(
        open_database(temp.path_str()?, OpenMode::OpenExisting)?,
        simple.schema.clone(),
        None,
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
        open_database(temp.path_str()?, OpenMode::OpenExisting)?,
        simple.schema.clone(),
        None,
    )?;
    assert!(matches!(
        engine.current_page(part, simple.kind, None, None, 10, &cancel),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    let (temp, part) = seed_simple_db("bad_retracted_null", simple)?;
    Connection::open(temp.path_str()?)?.execute_batch(
        "PRAGMA writable_schema = ON;
         UPDATE sqlite_master
         SET sql = replace(sql, 'retracted INTEGER NOT NULL', 'retracted INTEGER')
         WHERE name = 'facts_k0_versions';",
    )?;
    Connection::open(temp.path_str()?)?
        .execute("UPDATE facts_k0_versions SET retracted = NULL", [])?;
    let mut engine = Engine::open(
        open_database(temp.path_str()?, OpenMode::OpenExisting)?,
        simple.schema.clone(),
        None,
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
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone(), None),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Renamed property column must fail Engine::open with Damaged.
    let (temp, _) = seed_simple_db("renamed_col", simple)?;
    Connection::open(temp.path_str()?)?.execute(
        "ALTER TABLE facts_k0_versions RENAME COLUMN p1 TO p1_gone",
        [],
    )?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone(), None),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Extra column on metadata or kind table must fail with Damaged.
    let (temp, _) = seed_simple_db("extra_col", simple)?;
    Connection::open(temp.path_str()?)?
        .execute("ALTER TABLE facts_meta ADD COLUMN bogus TEXT", [])?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone(), None),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Changed column type must fail with Damaged.
    let (temp, _) = seed_simple_db("bad_col_type", simple)?;
    Connection::open(temp.path_str()?)?.execute_batch(
        "DROP TABLE facts_partitions;
         CREATE TABLE facts_partitions (partition_id INTEGER PRIMARY KEY, p0_fp TEXT NOT NULL);
         CREATE UNIQUE INDEX facts_idx_partitions_key ON facts_partitions(p0_fp);",
    )?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    match Engine::open(db, simple.schema.clone(), None) {
        Err(EngineError::Database(DatabaseError::Damaged { what })) => {
            assert!(what.contains("has type 'TEXT', expected 'BLOB'"), "{what}");
        }
        other => {
            return Err(format!("expected Damaged column type mismatch, got {other:?}").into());
        }
    }

    // Stray facts_* object must fail with Damaged, while non-facts_ user table is allowed.
    let (temp, _) = seed_simple_db("stray_facts_obj", simple)?;
    Connection::open(temp.path_str()?)?.execute_batch("CREATE TABLE facts_stray (id INTEGER);")?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone(), None),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    let (temp, _) = seed_simple_db("user_table_ok", simple)?;
    Connection::open(temp.path_str()?)?.execute_batch(
        "CREATE TABLE user_notes (id INTEGER PRIMARY KEY, body TEXT);
         CREATE INDEX user_idx_p0 ON facts_k0_versions(p0);",
    )?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    let engine = Engine::open(db, simple.schema.clone(), None)?;
    assert!(engine.need().is_none());

    // Wrong metadata column value type maps to Damaged.
    let (temp, _) = seed_simple_db("bad_meta_type", simple)?;
    Connection::open(temp.path_str()?)?.execute(
        "UPDATE facts_meta SET int_value = 'not-an-int' WHERE key = 'next_id'",
        [],
    )?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone(), None),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Garbage non-SQLite file maps to Damaged.
    let temp = TempDbFile::new("garbage_file");
    std::fs::write(
        temp.path_str()?,
        b"this is definitely not a sqlite database",
    )?;
    let err = open_database(temp.path_str()?, OpenMode::OpenExisting);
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
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone(), None),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Case-insensitive stray FACTS_* object fails with Damaged.
    let (temp, _) = seed_simple_db("stray_upper_facts", simple)?;
    Connection::open(temp.path_str()?)?.execute_batch("CREATE TABLE FACTS_STRAY (id INTEGER);")?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone(), None),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Hidden/virtual generated column is caught via PRAGMA table_xinfo.
    let (temp, _) = seed_simple_db("generated_col", simple)?;
    Connection::open(temp.path_str()?)?.execute(
        "ALTER TABLE facts_meta ADD COLUMN bogus INTEGER GENERATED ALWAYS AS (1) VIRTUAL",
        [],
    )?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone(), None),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Tampered view SQL fails with Damaged even when view columns match.
    let (temp, _) = seed_simple_db("tampered_view", simple)?;
    Connection::open(temp.path_str()?)?.execute_batch(
        "DROP VIEW facts_k0_current;
         CREATE VIEW facts_k0_current AS
             SELECT f.partition_id AS _partition_id, f.fact_id AS _fact_id, v.*
             FROM facts_k0_facts f
             JOIN facts_k0_versions v ON v.fact_id = f.fact_id AND v.is_current = 1
             WHERE 1 = 0;",
    )?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone(), None),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // An index of current versions with another condition fails with Damaged.
    let (temp, _) = seed_simple_db("other_condition", simple)?;
    Connection::open(temp.path_str()?)?.execute_batch(
        "DROP INDEX facts_idx_k0_versions_job;
         CREATE INDEX facts_idx_k0_versions_job
             ON facts_k0_versions(made_by_rule, made_by_anchor_id, fact_id)
             WHERE is_current = 0;",
    )?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone(), None),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Partial unique index fails with Damaged.
    let (temp, _) = seed_simple_db("partial_idx", simple)?;
    Connection::open(temp.path_str()?)?.execute_batch(
        "DROP INDEX facts_idx_k0_facts_part_key;
         CREATE UNIQUE INDEX facts_idx_k0_facts_part_key
             ON facts_k0_facts(partition_id, p0) WHERE fact_id > 0;",
    )?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    assert!(matches!(
        Engine::open(db, simple.schema.clone(), None),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    Ok(())
}

#[test]
fn tampering_retracted_fact_key_is_detected() -> TestResult {
    init_sqlite()?;
    let simple = open_simple_schema()?;
    let (temp, pid) = seed_simple_db("retracted_key_tamper", &simple)?;
    let cancel = AtomicBool::new(false);

    {
        let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
        let mut engine = Engine::open(db, simple.schema.clone(), None)?;
        let mut key_batch = FactBatch::new(&simple.schema);
        key_batch.add(RowKind::Kind(simple.kind))?;
        key_batch.set(simple.id_prop, Value::Integer(42))?;
        let mut cs = ChangeSet::new(&simple.schema);
        cs.retract(&key_batch, "retract")?;
        assert_eq!(engine.save(pid, &cs, Timestamp(2), &cancel)?.retracted, 1);
    }

    // Tamper with the retracted fact's key in facts_k0_facts.
    Connection::open(temp.path_str()?)?
        .execute("UPDATE facts_k0_facts SET p0 = 999 WHERE p0 = 42", [])?;

    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    let mut engine = Engine::open(db, simple.schema.clone(), None)?;
    let mut rec = FactBatch::new(&simple.schema);
    rec.add(RowKind::Kind(simple.kind))?;
    rec.set(simple.id_prop, Value::Integer(999))?;
    rec.set(simple.val_prop, Value::Text("hijacked"))?;
    let mut cs = ChangeSet::new(&simple.schema);
    cs.record(&rec, "hijack")?;
    assert!(matches!(
        engine.save(pid, &cs, Timestamp(3), &cancel),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));
    Ok(())
}

#[test]
fn moved_value_and_fact_id_collision_are_rejected() -> TestResult {
    init_sqlite()?;
    let mut schema = Schema::default();
    let k0 = schema.add_kind("alpha")?;
    let a_id = schema.add_property(
        k0,
        prop("id", PropertyType::Integer, Keep::Value, PropertyRole::Key),
    )?;
    let a_first = schema.add_property(
        k0,
        prop(
            "first",
            PropertyType::Integer,
            Keep::Value,
            PropertyRole::Optional,
        ),
    )?;
    schema.add_property(
        k0,
        prop(
            "second",
            PropertyType::Integer,
            Keep::Value,
            PropertyRole::Optional,
        ),
    )?;
    let schema = Arc::new(schema);

    let temp = TempDbFile::new("moved_value_and_collision");
    let cancel = AtomicBool::new(false);
    let pid = {
        let db = open_database(temp.path_str()?, OpenMode::OpenOrCreate)?;
        let mut engine = Engine::open(db, schema.clone(), None)?;
        let mut pk = FactBatch::new(&schema);
        pk.add(RowKind::PartitionKey)?;
        let pid = engine.open_partition(&pk, PartitionMode::Create)?;
        let mut batch = FactBatch::new(&schema);
        batch.add(RowKind::Kind(k0))?;
        batch.set(a_id, Value::Integer(10))?;
        batch.set(a_first, Value::Integer(5))?;
        let mut cs = ChangeSet::new(&schema);
        cs.record(&batch, "seed")?;
        engine.save(pid, &cs, Timestamp(1), &cancel)?;
        pid
    };

    // Each value is valid, but in the wrong column.
    let conn = Connection::open(temp.path_str()?)?;
    conn.execute("UPDATE facts_k0_versions SET p1 = NULL, p2 = p1", [])?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    let mut engine = Engine::open(db, schema.clone(), None)?;
    assert!(matches!(
        engine.current_page(pid, k0, None, None, 10, &cancel),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));
    drop(engine);

    // Rewind next_id to collide with an existing fact_id (while version_id is absent in k0_versions
    // after deleting it would break FK; instead insert a stray facts_k0_facts row at next_id).
    let next_id: i64 = conn.query_row(
        "SELECT int_value FROM facts_meta WHERE key = 'next_id'",
        [],
        |r| r.get(0),
    )?;
    conn.execute(
        "INSERT INTO facts_k0_facts (fact_id, partition_id, p0)
         VALUES (?1, ?2, 999)",
        rusqlite::params![next_id, pid.0],
    )?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    let mut engine = Engine::open(db, schema.clone(), None)?;
    let mut batch = FactBatch::new(&schema);
    batch.add(RowKind::Kind(k0))?;
    batch.set(a_id, Value::Integer(20))?;
    let mut cs = ChangeSet::new(&schema);
    cs.record(&batch, "collide")?;
    assert!(engine.save(pid, &cs, Timestamp(2), &cancel).is_err());
    Ok(())
}

#[test]
fn pages_are_read_in_index_order() -> TestResult {
    init_sqlite()?;
    let simple = open_simple_schema()?;
    let (temp, pid) = seed_simple_db("large_or_and_plan", &simple)?;
    // Verify EXPLAIN QUERY PLAN uses the partition index without a temp B-tree sort.
    let conn = Connection::open(temp.path_str()?)?;
    let mut stmt = conn.prepare(
        "EXPLAIN QUERY PLAN
         SELECT f.fact_id FROM facts_k0_facts f
         LEFT JOIN facts_k0_versions v ON v.fact_id = f.fact_id AND v.is_current = 1
         WHERE f.partition_id = ?1 AND f.fact_id > ?2
         ORDER BY f.fact_id ASC LIMIT 10",
    )?;
    let plan: Vec<String> = stmt
        .query_map(rusqlite::params![pid.0, 0_i64], |r| r.get::<_, String>(3))?
        .collect::<Result<_, _>>()?;
    let joined = plan.join(" | ");
    assert!(
        joined.contains("facts_idx_k0_facts_part"),
        "expected facts_idx_k0_facts_part in plan: {joined}"
    );
    assert!(
        !joined.contains("TEMP B-TREE"),
        "unexpected temp B-tree in plan: {joined}"
    );
    Ok(())
}

#[test]
fn file_missing_filter_catches_null_size_and_mtime_and_duplicate_keys() -> TestResult {
    init_sqlite()?;
    let mut schema = Schema::default();
    schema.add_input_folder("scans")?;
    let k = schema.add_kind("doc")?;
    let id = schema.add_property(
        k,
        prop("id", PropertyType::Integer, Keep::Value, PropertyRole::Key),
    )?;
    let file = schema.add_property(
        k,
        prop(
            "file",
            PropertyType::File,
            Keep::Value,
            PropertyRole::Optional,
        ),
    )?;
    let schema = Arc::new(schema);

    let temp = TempDbFile::new("file_half_null");
    let cancel = AtomicBool::new(false);
    let pid = {
        let db = open_database(temp.path_str()?, OpenMode::OpenOrCreate)?;
        let mut engine = Engine::open(db, schema.clone(), None)?;
        let mut pk = FactBatch::new(&schema);
        pk.add(RowKind::PartitionKey)?;
        let pid = engine.open_partition(&pk, PartitionMode::Create)?;
        let mut batch = FactBatch::new(&schema);
        batch.add(RowKind::Kind(k))?;
        batch.set(id, Value::Integer(1))?;
        batch.set(
            file,
            Value::File {
                origin: FileOrigin::InputFolder("scans"),
                path: RelativePath::new("a.pdf")?,
                meta: file_meta(10, 100, b"0123456789"),
            },
        )?;
        let mut cs = ChangeSet::new(&schema);
        cs.record(&batch, "seed")?;
        engine.save(pid, &cs, Timestamp(1), &cancel)?;
        pid
    };

    // Corrupt only p1_size to NULL: IsMissing filter must surface Damaged.
    let conn = Connection::open(temp.path_str()?)?;
    conn.execute("UPDATE facts_k0_versions SET p1_size = NULL", [])?;
    let db = open_database(temp.path_str()?, OpenMode::OpenExisting)?;
    let mut engine = Engine::open(db, schema.clone(), None)?;
    let missing_filter = Filter::Equals(file, None);
    assert!(matches!(
        engine.current_page(pid, k, Some(&missing_filter), None, 10, &cancel),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    // Also verify duplicate fact rows for the same key are reported as Damaged by facts_by_key.
    conn.execute_batch(
        "UPDATE facts_k0_versions SET p1_size = 10;
         DROP INDEX facts_idx_k0_facts_part_key;
         INSERT INTO facts_k0_facts (fact_id, partition_id, p0)
         VALUES (99, 1, 1);",
    )?;
    let mut rec = FactBatch::new(&schema);
    rec.add(RowKind::Kind(k))?;
    rec.set(id, Value::Integer(1))?;
    let mut cs = ChangeSet::new(&schema);
    cs.record(&rec, "dup-key-check")?;
    assert!(matches!(
        engine.save(pid, &cs, Timestamp(2), &cancel),
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));
    Ok(())
}

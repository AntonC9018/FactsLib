//! The tables and queries of the engine in SQLite.

#![forbid(unsafe_code)]

mod columns;
mod counting;
mod encoding;
mod error;
mod files;
mod filter;
mod lock_wait;
mod runs;
mod schema_sql;
mod with;

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use facts_core::RelativePathBuf;
use facts_core::{
    AnchorId, AttemptEnding, AttemptEntryPage, AttemptId, AttemptsOf, BeforeAttempt, Comparison,
    Database, DatabaseError, FactBatch, FactId, FileMeta, FileOrigin, FilePlace, FileWriterId,
    FilesState, Filter, Fingerprint, JobId, Kind, KindId, MadeBy, ManualEntryPage, NewAttempts,
    NewRerunRequest, NewVersion, Observation, Page, PageRequest, PartitionId, Property, PropertyId,
    PropertyRole, RecordedFile, RowKind, RuleId, RunEnding, RunId, RunPage, SaveNumber, Schema,
    StoredCandidate, StoredCollision, StoredCollisionPage, StoredContent, StoredFact, StoredJob,
    StoredManualEntry, StoredMatch, StoredRun, StoredVersion, Timestamp, Value, VersionContent,
    VersionId, WhichJobs, properties_with_ids,
};
use rusqlite::config::DbConfig;
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OpenFlags, params, params_from_iter};

use crate::columns::{Columns, execute, for_each_row, query, read_page, read_rows};
use crate::counting::{
    IS_BY_HAND, IS_CANDIDATE, Joined, JoinedFacts, add_live_versions, check_maker, is_current,
    is_derived, live_versions, select_ranked,
};
use crate::encoding::{
    Field, VersionMeta, compared_param, fields_of_row, hash_version, key_of_fields, key_params,
    push_field_params, push_key_params, read_field, read_key,
};
use crate::error::{damaged, internal, map_sqlite_error, refused};
use crate::filter::compile_filter;
use crate::lock_wait::LockWait;
use crate::schema_sql::{
    ColumnSpec, NEXT_ID, NEXT_SAVE, compared_column, compared_columns, file_properties,
    kind_facts_table, kind_versions_table, names, read_id, take_numbers, version_columns,
};
use crate::with::{Reads, With};

/// Controls whether opening a SQLite database creates a missing file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenMode {
    OpenOrCreate,
    OpenExisting,
}

/// How to open a SQLite database.
#[expect(
    missing_debug_implementations,
    reason = "printing it would show the password"
)]
#[derive(Clone, Copy)]
pub struct OpenOptions<'a> {
    /// The path of the file, or `:memory:`.
    pub path: &'a str,
    /// Must be empty: databases with a password are not supported yet.
    pub password: &'a str,
    /// The name of the SQLite VFS, or `None` for SQLite's default.
    pub vfs: Option<&'a str>,
    pub mode: OpenMode,
    /// How long to wait for locks, rounded up to whole milliseconds. SQLite allows at most
    /// `i32::MAX` milliseconds.
    pub busy_timeout: Duration,
}

const IN_MEMORY: &str = ":memory:";

/// SQLite implementation of [`facts_core::Database`].
#[derive(Debug)]
pub struct SqliteDatabase {
    conn: Connection,
    busy_timeout: Duration,
    engine_folder: Option<PathBuf>,
    /// The saved schema, once it was read or created.
    schema: Option<Arc<Schema>>,
    /// What a roll back sets `schema` to.
    schema_before_transaction: Option<Arc<Schema>>,
}

impl SqliteDatabase {
    /// Opens a SQLite database.
    pub fn open(options: &OpenOptions<'_>) -> Result<Self, DatabaseError> {
        if !options.password.is_empty() {
            return Err(refused("databases with a password are not supported yet"));
        }
        if options.path.is_empty() {
            return Err(refused("the path must not be empty"));
        }
        if options.path.contains('\0') {
            return Err(refused("the path must not contain NUL bytes"));
        }
        if let Some(vfs) = options.vfs
            && vfs.contains('\0')
        {
            return Err(refused("the VFS name must not contain NUL bytes"));
        }
        let busy_timeout = busy_timeout_for_sqlite(options.busy_timeout)?;

        let flags = match options.mode {
            OpenMode::OpenOrCreate => {
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
            }
            OpenMode::OpenExisting => OpenFlags::SQLITE_OPEN_READ_WRITE,
        };
        let conn = match options.vfs {
            Some(vfs) => Connection::open_with_flags_and_vfs(options.path, flags, vfs),
            None => Connection::open_with_flags(options.path, flags),
        }
        .map_err(map_sqlite_error)?;
        conn.busy_timeout(busy_timeout).map_err(map_sqlite_error)?;
        // Otherwise SQLite plans a query again for each value it is run with.
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG, true)
            .map_err(map_sqlite_error)?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(map_sqlite_error)?;
        if options.path != IN_MEMORY {
            conn.execute_batch("PRAGMA journal_mode = WAL;")
                .map_err(map_sqlite_error)?;
        }

        Ok(Self {
            conn,
            busy_timeout,
            engine_folder: engine_folder_of(options)?,
            schema: None,
            schema_before_transaction: None,
        })
    }

    /// Lets a wait for a lock end before the busy timeout has passed. `is_stopped` is asked before each
    /// new try to get the lock, at least every 25 milliseconds. Once it returns true, the wait ends with
    /// [`DatabaseError::Busy`].
    pub fn stop_waiting_if(
        &mut self,
        is_stopped: impl Fn() -> bool + Send + 'static,
    ) -> Result<(), DatabaseError> {
        let mut wait = LockWait::new(self.busy_timeout);
        self.conn
            .busy_handler(Some(move |tries| {
                !is_stopped() && wait.sleep_before_retry(tries)
            }))
            .map_err(map_sqlite_error)
    }

    fn require_schema(&self) -> Result<&Arc<Schema>, DatabaseError> {
        self.schema
            .as_ref()
            .ok_or_else(|| internal("schema has not been loaded"))
    }

    fn require_kind(&self, id: KindId) -> Result<&Kind, DatabaseError> {
        self.require_schema()?
            .kind(id)
            .ok_or_else(|| internal(format!("unknown kind id: {}", id.0)))
    }
}

/// Returns the folder next to the database, whose name is that of the database and `.facts`. Every way
/// to write the path of the database gives the same one.
fn engine_folder_of(options: &OpenOptions<'_>) -> Result<Option<PathBuf>, DatabaseError> {
    let path = options.path;
    // SQLite shares a database of this VFS within the process only if its name starts like this.
    let is_private_memdb = options.vfs == Some("memdb") && !path.starts_with(['/', '\\']);
    if path == IN_MEMORY || is_private_memdb {
        return Ok(None);
    }
    let database = std::fs::canonicalize(path)
        .or_else(|error| {
            // A VFS may keep the database somewhere else. Then there is only its name.
            if error.kind() == ErrorKind::NotFound && options.vfs.is_some() {
                std::path::absolute(path)
            } else {
                Err(error)
            }
        })
        .map_err(|error| refused(&format!("the path cannot be resolved: {error}")))?;
    let mut folder = without_verbatim_prefix(database).into_os_string();
    folder.push(".facts");
    Ok(Some(folder.into()))
}

/// Returns the usual form of a path like `\\?\C:\theses.db`, which Windows gives for a resolved one. The host
/// gets the paths of files, and many programs cannot open that form.
fn without_verbatim_prefix(path: PathBuf) -> PathBuf {
    let usual = path.to_str().and_then(|text| {
        let rest = text.strip_prefix(r"\\?\")?;
        Some(match rest.strip_prefix(r"UNC\") {
            Some(share) => format!(r"\\{share}"),
            None => rest.to_owned(),
        })
    });
    match usual {
        // Some names, such as those that end with a dot, have only the other form.
        Some(usual)
            if std::path::absolute(&usual).is_ok_and(|absolute| absolute == Path::new(&usual)) =>
        {
            usual.into()
        }
        Some(_) | None => path,
    }
}

/// Rounds a busy timeout up to whole milliseconds, or refuses one that SQLite cannot hold.
fn busy_timeout_for_sqlite(timeout: Duration) -> Result<Duration, DatabaseError> {
    let max_ms = u64::from(i32::MAX.unsigned_abs());
    if timeout > Duration::from_millis(max_ms) {
        return Err(refused("the busy timeout is too long"));
    }
    let ms = u64::try_from(timeout.as_millis())
        .ok()
        .ok_or_else(|| refused("the busy timeout is too long"))?;
    let rounded = if Duration::from_millis(ms) < timeout {
        ms.checked_add(1)
            .ok_or_else(|| refused("the busy timeout is too long"))?
    } else {
        ms
    };
    Ok(Duration::from_millis(rounded))
}

impl SqliteDatabase {
    fn begin_with(&mut self, sql: &str) -> Result<(), DatabaseError> {
        self.conn.execute_batch(sql).map_err(map_sqlite_error)?;
        self.schema_before_transaction.clone_from(&self.schema);
        Ok(())
    }

    /// Reads the current version of each of these facts, in the same order. Each must have one.
    fn read_by_id(
        &self,
        partition: PartitionId,
        kind_id: KindId,
        ids: &[FactId],
        mut read: impl FnMut(&Version<'_>) -> Result<(), DatabaseError>,
    ) -> Result<(), DatabaseError> {
        let schema = self.require_schema()?;
        let sql = format!(
            "{} AND f.fact_id = ?2",
            select_facts(schema, kind_id, Joined::Counted)?
        );
        let mut statement = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        for id in ids {
            let mut is_found = false;
            for_each_row(&mut statement, params![partition.0, id.0], |mut columns| {
                let version = read_version(&mut columns, partition, schema, kind_id)?;
                if version.meta.retracted {
                    return Err(internal(format!("fact {} has no current version", id.0)));
                }
                is_found = true;
                read(&version)
            })?;
            if !is_found {
                return Err(internal(format!("there is no fact {}", id.0)));
            }
        }
        Ok(())
    }

    /// Reads the row that `sql` selects for each key. Its parameters are the partition and the key.
    fn find_by_key<T>(
        &self,
        sql: &str,
        partition: PartitionId,
        kind: &Kind,
        keys: &[&[Fingerprint]],
        mut read: impl FnMut(&mut Columns<'_>) -> Result<T, DatabaseError>,
    ) -> Result<Vec<Option<T>>, DatabaseError> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let mut statement = self.conn.prepare(sql).map_err(map_sqlite_error)?;
        let key_props: Vec<_> = kind
            .key_properties()
            .map(|(_, property)| property)
            .collect();
        let mut params = Vec::with_capacity(key_props.len().saturating_add(1));
        keys.iter()
            .map(|key| {
                params.clear();
                params.push(SqlValue::Integer(partition.0));
                push_key_params(&key_props, key, &mut params)?;
                let mut found =
                    read_rows(&mut statement, params_from_iter(&params), |mut columns| {
                        read(&mut columns)
                    })?;
                if found.len() > 1 {
                    return Err(damaged(format!(
                        "several facts of kind '{}' have the same key",
                        kind.name
                    )));
                }
                Ok(found.pop())
            })
            .collect()
    }
}

/// Reads a page of facts `f` in the order of their ids.
struct PageQuery {
    /// Follows a query that has a `WHERE`, whose parameter `?1` is the partition.
    conditions: Vec<String>,
    params: Vec<SqlValue>,
    max_rows: u32,
}

impl PageQuery {
    fn new(partition: PartitionId, after: Option<FactId>, max_rows: u32) -> Self {
        let mut query = Self {
            conditions: Vec::new(),
            params: vec![SqlValue::Integer(partition.0)],
            max_rows,
        };
        if let Some(after) = after {
            query.params.push(SqlValue::Integer(after.0));
            query.conditions.push(" AND f.fact_id > ?2".to_owned());
        }
        query
    }

    /// Adds a condition on `table`. A fact without a version stays.
    fn filter(
        &mut self,
        kind: &Kind,
        table: &str,
        filter: Option<&Filter>,
    ) -> Result<(), DatabaseError> {
        if let Some(filter) = filter {
            let condition = compile_filter(kind, table, filter, &mut self.params)?;
            self.conditions
                .push(format!(" AND ({table}.fact_id IS NULL OR {condition})"));
        }
        Ok(())
    }

    /// Calls `read`, which returns the fact, for each row. Returns the last fact if more follow.
    fn read(
        self,
        conn: &Connection,
        sql: &str,
        cancelled: &AtomicBool,
        read: impl FnMut(&mut Columns<'_>) -> Result<FactId, DatabaseError>,
    ) -> Result<Option<FactId>, DatabaseError> {
        let sql = format!("{sql}{} ORDER BY f.fact_id ASC", self.conditions.concat());
        read_page(conn, &sql, self.params, self.max_rows, cancelled, read)
    }
}

impl Database for SqliteDatabase {
    fn engine_folder(&self) -> Option<PathBuf> {
        self.engine_folder.clone()
    }

    fn begin(&mut self) -> Result<(), DatabaseError> {
        self.begin_with("BEGIN IMMEDIATE")
    }

    fn begin_read(&mut self) -> Result<(), DatabaseError> {
        self.begin_with("BEGIN DEFERRED")
    }

    fn commit(&mut self) -> Result<(), DatabaseError> {
        self.conn.execute_batch("COMMIT").map_err(map_sqlite_error)
    }

    fn roll_back(&mut self) -> Result<(), DatabaseError> {
        self.schema = self.schema_before_transaction.take();
        // SQLite rolls back by itself after some errors.
        if self.conn.is_autocommit() {
            return Ok(());
        }
        self.conn
            .execute_batch("ROLLBACK")
            .map_err(map_sqlite_error)
    }

    fn read_schema(&mut self) -> Result<Option<Schema>, DatabaseError> {
        // One transaction for all the reads, so that another process cannot create the tables in
        // between. It ends when dropped.
        let transaction = if self.conn.is_autocommit() {
            let begun = self.conn.unchecked_transaction();
            Some(begun.map_err(map_sqlite_error)?)
        } else {
            None
        };
        let schema = schema_sql::read_schema(&self.conn)?;
        drop(transaction);
        self.schema = schema.clone().map(Arc::new);
        Ok(schema)
    }

    fn create_tables(&mut self, schema: &Schema) -> Result<(), DatabaseError> {
        schema_sql::create_tables(&self.conn, schema)?;
        self.schema = Some(Arc::new(schema.clone()));
        Ok(())
    }

    fn files_state(&mut self) -> Result<FilesState, DatabaseError> {
        files::read_state(&self.conn)
    }

    fn renew_files_id(&mut self) -> Result<(), DatabaseError> {
        files::renew_id(&self.conn)
    }

    fn set_files_in_use(&mut self) -> Result<(), DatabaseError> {
        files::set_in_use(&self.conn)
    }

    fn find_partition(
        &mut self,
        key: &[Fingerprint],
    ) -> Result<Option<PartitionId>, DatabaseError> {
        let properties = self.require_schema()?.partition_properties();
        let columns = compared_columns(properties_with_ids(properties))?;
        let ids = query(
            &self.conn,
            &format!(
                "SELECT partition_id FROM facts_partitions WHERE TRUE{}",
                key_condition("facts_partitions", &columns, 1)
            ),
            params_from_iter(key_params(properties_with_ids(properties), key)?),
            |mut columns| columns.integer("partition_id"),
        )?;
        match *ids {
            [] => Ok(None),
            [id] => Ok(Some(PartitionId(id))),
            // The unique index prevents this, except if the key has no properties.
            _ => Err(damaged("several partitions have the same key")),
        }
    }

    fn insert_partition(
        &mut self,
        id: PartitionId,
        key: &[Fingerprint],
    ) -> Result<(), DatabaseError> {
        let properties = self.require_schema()?.partition_properties();
        let columns = compared_columns(properties_with_ids(properties))?;
        let mut params = vec![SqlValue::Integer(id.0)];
        params.extend(key_params(properties_with_ids(properties), key)?);
        execute(
            &self.conn,
            &insert_sql("facts_partitions", ["partition_id"], &columns),
            params_from_iter(params),
        )
    }

    fn take_ids(&mut self, count: u32) -> Result<i64, DatabaseError> {
        take_numbers(&self.conn, NEXT_ID, count)
    }

    fn take_save_number(&mut self) -> Result<SaveNumber, DatabaseError> {
        take_numbers(&self.conn, NEXT_SAVE, 1).map(SaveNumber)
    }

    fn find_facts(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        keys: &[&[Fingerprint]],
    ) -> Result<Vec<Option<FactId>>, DatabaseError> {
        let kind = self.require_kind(kind_id)?;
        let sql = format!(
            "SELECT f.fact_id FROM {} f WHERE f.partition_id = ?1{}",
            kind_facts_table(kind_id),
            key_condition("f", &compared_columns(kind.key_properties())?, 2)
        );
        self.find_by_key(&sql, partition, kind, keys, |columns| {
            columns.integer("fact_id").map(FactId)
        })
    }

    fn facts_by_key(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        keys: &[&[Fingerprint]],
    ) -> Result<Vec<Option<StoredFact>>, DatabaseError> {
        let schema = self.require_schema()?;
        let kind = self.require_kind(kind_id)?;
        let sql = format!(
            "{}{}",
            select_facts(schema, kind_id, Joined::ByHand)?,
            key_condition("f", &compared_columns(kind.key_properties())?, 2)
        );
        self.find_by_key(&sql, partition, kind, keys, |columns| {
            read_fact(columns, partition, schema, kind_id)
        })
    }

    fn facts_of_kind(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
    ) -> Result<Vec<StoredFact>, DatabaseError> {
        let schema = self.require_schema()?;
        let sql = format!(
            "{} ORDER BY f.fact_id ASC",
            select_facts(schema, kind_id, Joined::ByHand)?
        );
        query(&self.conn, &sql, params![partition.0], |mut columns| {
            read_fact(&mut columns, partition, schema, kind_id)
        })
    }

    fn facts_output_by(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        rule: RuleId,
        anchors: &[AnchorId],
    ) -> Result<Vec<StoredFact>, DatabaseError> {
        let schema = self.require_schema()?;
        let sql = select_facts_output_by(kind_id, self.require_kind(kind_id)?)?;
        let mut statement = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        let mut facts = Vec::new();
        for anchor in anchors {
            facts.extend(read_rows(
                &mut statement,
                params![partition.0, rule.0, anchor.0],
                |mut columns| read_fact(&mut columns, partition, schema, kind_id),
            )?);
        }
        Ok(facts)
    }

    fn insert_versions(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        versions: &[NewVersion<'_>],
    ) -> Result<(), DatabaseError> {
        if versions.is_empty() {
            return Ok(());
        }
        let kind = self.require_kind(kind_id)?;
        let facts_table = kind_facts_table(kind_id);
        let key_cols = compared_columns(kind.key_properties())?;
        let key_props: Vec<_> = kind
            .key_properties()
            .map(|(_, property)| property)
            .collect();
        let prepare = |sql: &str| self.conn.prepare(sql).map_err(map_sqlite_error);
        let mut insert_fact = prepare(&insert_sql(
            &facts_table,
            ["fact_id", "partition_id"],
            &key_cols,
        ))?;
        let mut clear_current = prepare(&format!(
            "UPDATE {} SET is_current = 0
             WHERE fact_id = ?1 AND is_current = 1
                 AND IFNULL(made_by_rule, -1) = ?2 AND IFNULL(made_by_anchor_id, -1) = ?3",
            kind_versions_table(kind_id)
        ))?;
        let mut insert_version = prepare(&insert_version_sql(kind_id, kind)?)?;
        let mut fact_params = Vec::with_capacity(key_props.len().saturating_add(2));

        for version in versions {
            let fact = version.fact.0;
            if fact == version.version.0 {
                fact_params.clear();
                fact_params.push(SqlValue::Integer(fact));
                fact_params.push(SqlValue::Integer(partition.0));
                push_key_params(&key_props, &version.key, &mut fact_params)?;
                insert_fact
                    .execute(params_from_iter(&fact_params))
                    .map_err(map_sqlite_error)?;
            } else {
                let job = version.made_by.map(|made_by| made_by.job);
                clear_current
                    .execute(params![
                        fact,
                        job.map_or(-1, |job| i64::from(job.rule.0)),
                        job.map_or(-1, |job| job.anchor.0)
                    ])
                    .map_err(map_sqlite_error)?;
            }
            insert_version
                .execute(params_from_iter(version_params(kind, partition, version)?))
                .map_err(map_sqlite_error)?;
        }
        Ok(())
    }

    fn withdraw_manual_entries(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        facts: &[FactId],
    ) -> Result<(), DatabaseError> {
        let sql = format!(
            "UPDATE {} SET is_current = 0
             WHERE partition_id = ?1 AND fact_id = ?2 AND is_current = 1 AND made_by_rule IS NULL",
            kind_versions_table(kind_id)
        );
        let mut statement = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        for fact in facts {
            let updated = statement
                .execute(params![partition.0, fact.0])
                .map_err(map_sqlite_error)?;
            if updated != 1 {
                return Err(internal(format!("fact {} has no manual entry", fact.0)));
            }
        }
        Ok(())
    }

    fn insert_rerun_requests(
        &mut self,
        requests: &[NewRerunRequest<'_>],
    ) -> Result<(), DatabaseError> {
        runs::insert_rerun_requests(&self.conn, requests)
    }

    fn current_page(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<Page, DatabaseError> {
        let schema = self.require_schema()?;
        let kind = self.require_kind(kind_id)?;
        let mut query = PageQuery::new(partition, after, max_rows);
        query.filter(kind, "v", filter)?;
        // Facts without a valid version stay in the result, so that reading them reports damage.
        let sql = format!(
            "{} AND {}",
            select_facts(schema, kind_id, Joined::Counted)?,
            is_current(schema, kind_id)
        );
        let mut facts = FactBatch::new(schema);
        let next_after = query.read(&self.conn, &sql, cancelled, |columns| {
            let version = read_version(columns, partition, schema, kind_id)?;
            if version.meta.retracted {
                return Err(internal("the query returned a retracted fact"));
            }
            add_version(&mut facts, kind_id, kind, &version)?;
            Ok(version.fact)
        })?;
        Ok(Page { facts, next_after })
    }

    fn manual_entries(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<ManualEntryPage, DatabaseError> {
        let schema = self.require_schema()?;
        let kind = self.require_kind(kind_id)?;
        let mut query = PageQuery::new(partition, after, max_rows);
        query.filter(kind, "v", filter)?;
        // A retraction has only the key, so its other properties are not missing but unknown.
        let needs_content = filter.is_some_and(|it| it.property_outside_key(kind).is_some());
        let with_content = if needs_content {
            " AND v.retracted IS NOT 1"
        } else {
            ""
        };
        let sql = format!(
            "SELECT {} FROM {} v CROSS JOIN {} f ON f.fact_id = v.fact_id
             WHERE v.partition_id = ?1 AND v.is_current = 1 AND v.made_by_rule IS NULL{with_content}",
            fact_columns(kind)?,
            kind_versions_table(kind_id),
            kind_facts_table(kind_id)
        );
        let mut facts = FactBatch::new(schema);
        let mut entries = Vec::new();
        let next_after = query.read(&self.conn, &sql, cancelled, |columns| {
            let version = read_version(columns, partition, schema, kind_id)?;
            add_version(&mut facts, kind_id, kind, &version)?;
            entries.push(StoredManualEntry {
                fact: version.fact,
                is_retraction: version.meta.retracted,
                note: version.meta.note.to_owned(),
                entered_at: Timestamp(version.meta.recorded_at),
                jobs_version: version.meta.jobs_version.map(VersionId),
            });
            Ok(version.fact)
        })?;
        Ok(ManualEntryPage {
            entries,
            facts,
            next_after,
        })
    }

    fn collisions(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<StoredCollisionPage, DatabaseError> {
        let schema = self.require_schema()?;
        let kind = self.require_kind(kind_id)?;
        let mut query = PageQuery::new(partition, after, max_rows);
        query.filter(kind, "f", filter)?;
        let facts_table = kind_facts_table(kind_id);
        let versions_table = kind_versions_table(kind_id);
        let mut with = With::default();
        add_live_versions(schema, kind_id, Reads::Some, &mut with)?;
        // The first count is only there because it is much faster.
        let sql = format!(
            "{with}SELECT f.fact_id, EXISTS (
    SELECT 1 FROM {versions_table} v
    WHERE v.fact_id = f.fact_id AND {IS_BY_HAND}
)
FROM {facts_table} f
WHERE f.partition_id = ?1
    AND (SELECT COUNT(*) FROM {versions_table} v
         WHERE v.fact_id = f.fact_id AND v.is_current = 1) > 1
    AND (SELECT COUNT(*) FROM {} c
         WHERE c.fact_id = f.fact_id AND {IS_CANDIDATE}) > 1",
            live_versions(schema, kind_id)?
        );
        let candidates = select_ranked(
            schema,
            kind_id,
            "c.version_id, c.made_by_rule, c.made_by_anchor_id",
            "?1",
            IS_CANDIDATE,
        )?;
        let mut select_candidates = self
            .conn
            .prepare(&format!("{with}{candidates}"))
            .map_err(map_sqlite_error)?;
        let mut collisions = Vec::new();
        let next_after = query.read(&self.conn, &sql, cancelled, |columns| {
            let fact = FactId(columns.integer("fact_id")?);
            let has_manual_entry = columns.integer("EXISTS")? != 0;
            let candidates = read_rows(&mut select_candidates, params![fact.0], |mut columns| {
                let version = VersionId(columns.integer("version_id")?);
                let rule = RuleId(read_id(&mut columns, "made_by_rule")?);
                check_maker(schema, kind_id, fact.0, rule)?;
                let anchor = AnchorId(columns.integer("made_by_anchor_id")?);
                Ok(StoredCandidate {
                    job: JobId { rule, anchor },
                    version,
                })
            })?;
            collisions.push(StoredCollision {
                candidates,
                has_manual_entry,
            });
            Ok(fact)
        })?;
        Ok(StoredCollisionPage {
            collisions,
            next_after,
        })
    }

    fn jobs_versions(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        facts: &[FactId],
    ) -> Result<Vec<Option<VersionId>>, DatabaseError> {
        let schema = self.require_schema()?;
        let source = JoinedFacts::new(schema, kind_id, Joined::OfJobs, Reads::Some)?;
        let sql = format!(
            "{}SELECT v.version_id
{}
WHERE f.partition_id = ?1 AND f.fact_id = ?2",
            source.with,
            source.facts_first()
        );
        let mut statement = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        facts
            .iter()
            .map(|fact| {
                read_rows(
                    &mut statement,
                    params![partition.0, fact.0],
                    |mut columns| Ok(columns.optional_integer("version_id")?.map(VersionId)),
                )?
                .pop()
                .ok_or_else(|| internal(format!("there is no fact {}", fact.0)))
            })
            .collect()
    }

    fn versions(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        versions: &[VersionId],
    ) -> Result<FactBatch, DatabaseError> {
        let schema = self.require_schema()?;
        let kind = self.require_kind(kind_id)?;
        let sql = format!(
            "SELECT {} FROM {} v JOIN {} f ON f.fact_id = v.fact_id
             WHERE f.partition_id = ?1 AND v.version_id = ?2",
            fact_columns(kind)?,
            kind_versions_table(kind_id),
            kind_facts_table(kind_id)
        );
        let mut statement = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        let mut facts = FactBatch::new(schema);
        for id in versions {
            let mut is_found = false;
            for_each_row(&mut statement, params![partition.0, id.0], |mut columns| {
                let version = read_version(&mut columns, partition, schema, kind_id)?;
                if version.meta.retracted {
                    return Err(damaged(format!("version {} has no content", id.0)));
                }
                is_found = true;
                add_version(&mut facts, kind_id, kind, &version)
            })?;
            if !is_found {
                return Err(damaged(format!("version {} is missing", id.0)));
            }
        }
        Ok(facts)
    }

    fn keys(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        facts: &[FactId],
    ) -> Result<FactBatch, DatabaseError> {
        let schema = self.require_schema()?;
        let kind = self.require_kind(kind_id)?;
        // The facts table has only what keys are compared by. The first version of a fact has its id, and
        // always the key.
        let sql = format!(
            "SELECT {} FROM {} f JOIN {} v ON v.version_id = f.fact_id
             WHERE f.partition_id = ?1 AND f.fact_id = ?2",
            fact_columns(kind)?,
            kind_facts_table(kind_id),
            kind_versions_table(kind_id)
        );
        let mut statement = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        let mut keys = FactBatch::new(schema);
        for fact in facts {
            let mut is_found = false;
            for_each_row(
                &mut statement,
                params![partition.0, fact.0],
                |mut columns| {
                    let version = read_version(&mut columns, partition, schema, kind_id)?;
                    is_found = true;
                    add_key(&mut keys, kind_id, kind, &version)
                },
            )?;
            if !is_found {
                return Err(damaged(format!(
                    "fact {} or its first version is missing",
                    fact.0
                )));
            }
        }
        Ok(keys)
    }

    fn makers(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        versions: &[VersionId],
    ) -> Result<Vec<Option<MadeBy>>, DatabaseError> {
        let schema = self.require_schema()?;
        let sql = format!(
            "SELECT fact_id, attempt_id, made_by_rule, made_by_anchor_id FROM {}
             WHERE partition_id = ?1 AND version_id = ?2",
            kind_versions_table(kind)
        );
        let mut statement = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        versions
            .iter()
            .map(|version| {
                read_rows(
                    &mut statement,
                    params![partition.0, version.0],
                    |mut columns| {
                        let fact = columns.integer("fact_id")?;
                        let made_by = runs::read_made_by(&mut columns)?;
                        if let Some(made_by) = made_by {
                            check_maker(schema, kind, fact, made_by.job.rule)?;
                        }
                        Ok(made_by)
                    },
                )?
                .pop()
                .ok_or_else(|| damaged(format!("version {} is missing", version.0)))
            })
            .collect()
    }

    fn facts_by_id(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        ids: &[FactId],
    ) -> Result<FactBatch, DatabaseError> {
        let kind = self.require_kind(kind_id)?;
        let mut facts = FactBatch::new(self.require_schema()?);
        self.read_by_id(partition, kind_id, ids, |version| {
            add_version(&mut facts, kind_id, kind, version)
        })?;
        Ok(facts)
    }

    fn fingerprints(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        properties: &[PropertyId],
        facts: &[FactId],
    ) -> Result<Vec<Vec<Option<Fingerprint>>>, DatabaseError> {
        let mut fingerprints = Vec::with_capacity(facts.len());
        self.read_by_id(partition, kind_id, facts, |version| {
            let values = properties
                .iter()
                .map(|&id| Ok(version.field(id)?.fingerprint))
                .collect::<Result<Vec<_>, DatabaseError>>()?;
            fingerprints.push(values);
            Ok(())
        })?;
        Ok(fingerprints)
    }

    fn find_matches(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        conditions: &[(PropertyId, Comparison)],
        searches: &[Vec<Option<Fingerprint>>],
    ) -> Result<Vec<Vec<StoredMatch>>, DatabaseError> {
        let schema = self.require_schema()?;
        let kind = self.require_kind(kind_id)?;
        let properties = conditions
            .iter()
            .map(|(id, _)| require_property(kind, *id))
            .collect::<Result<Vec<_>, _>>()?;
        let mut statement = self
            .conn
            .prepare(&select_matches(schema, kind_id, kind, conditions)?)
            .map_err(map_sqlite_error)?;
        searches
            .iter()
            .map(|values| {
                let mut params = vec![SqlValue::Integer(partition.0)];
                if values.len() != properties.len() {
                    return Err(internal(format!(
                        "a search has {} values instead of {}",
                        values.len(),
                        properties.len()
                    )));
                }
                for (property, value) in properties.iter().zip(values) {
                    params.push(match value {
                        Some(value) => compared_param(property, *value)?,
                        None => SqlValue::Null,
                    });
                }
                read_rows(&mut statement, params_from_iter(params), |mut columns| {
                    let fact = columns.integer("fact_id")?;
                    if columns.integer("is_damaged")? != 0 {
                        return Err(damaged(format!(
                            "the current version of fact {fact} has an invalid retracted flag"
                        )));
                    }
                    let version = VersionId(columns.integer("version_id")?);
                    let (made_by, made_in) = runs::read_maker(&mut columns, fact)?;
                    if let Some(made_by) = made_by {
                        check_maker(schema, kind_id, fact, made_by.rule)?;
                    }
                    Ok(StoredMatch {
                        fact: FactId(fact),
                        version,
                        made_by,
                        made_in,
                    })
                })
            })
            .collect()
    }

    fn facts_with_file(
        &mut self,
        partition: PartitionId,
        place: &FilePlace<'_>,
    ) -> Result<FactBatch, DatabaseError> {
        let schema = self.require_schema()?;
        let kind = self.require_kind(place.kind)?;
        // Starts with the versions, which have an index for their files.
        let source = JoinedFacts::new(schema, place.kind, Joined::Counted, Reads::Some)?;
        let sql = format!(
            "{}SELECT {}
{}
WHERE v.partition_id = ?1 AND v.is_current = 1 AND v.retracted IS NOT 1{}
ORDER BY f.fact_id ASC",
            source.with,
            fact_columns(kind)?,
            source.versions_first(),
            files::place_condition("v.", place.property, 2)
        );
        let mut params = vec![SqlValue::Integer(partition.0)];
        params.extend(files::place_params(place.origin, place.path));
        let mut facts = FactBatch::new(schema);
        let mut statement = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        for_each_row(&mut statement, params_from_iter(params), |mut columns| {
            let version = read_version(&mut columns, partition, schema, place.kind)?;
            add_version(&mut facts, place.kind, kind, &version)
        })?;
        Ok(facts)
    }

    fn update_file(
        &mut self,
        partition: PartitionId,
        place: &FilePlace<'_>,
        meta: &FileMeta,
    ) -> Result<(), DatabaseError> {
        files::update_file(&self.conn, partition, place, meta)
    }

    fn current_file_paths(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        property: PropertyId,
    ) -> Result<Vec<(FactId, RelativePathBuf)>, DatabaseError> {
        let schema = self.require_schema()?;
        files::current_paths(&self.conn, schema, partition, kind, property)
    }

    fn recorded_files(
        &mut self,
        partition: Option<PartitionId>,
        kind: KindId,
        property: PropertyId,
    ) -> Result<Vec<RecordedFile>, DatabaseError> {
        files::recorded_files(&self.conn, partition, kind, property)
    }

    fn written_files(&mut self) -> Result<Vec<(FileWriterId, u32)>, DatabaseError> {
        let schema = self.require_schema()?;
        let mut files = Vec::new();
        for (kind_id, kind) in schema.kinds_with_ids() {
            // Only facts that rules make have written files.
            if file_properties(kind).next().is_none() || !is_derived(schema, kind_id) {
                continue;
            }
            // A version whose fact is missing stays in the result, so that reading it reports damage.
            let sql = format!(
                "SELECT v.partition_id, {} FROM {} v LEFT JOIN {} f ON f.fact_id = v.fact_id
                 WHERE v.is_current = 1",
                fact_columns(kind)?,
                kind_versions_table(kind_id),
                kind_facts_table(kind_id)
            );
            let mut statement = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
            for_each_row(&mut statement, [], |mut columns| {
                let partition = PartitionId(columns.integer("partition_id")?);
                let version = read_version(&mut columns, partition, schema, kind_id)?;
                for field in &version.fields {
                    if let Value::File {
                        origin: FileOrigin::Written { by, index },
                        ..
                    } = field.value
                    {
                        files.push((by, index));
                    }
                }

                Ok(())
            })?;
        }
        Ok(files)
    }

    fn insert_run(
        &mut self,
        run: RunId,
        partition: PartitionId,
        started_at: Timestamp,
    ) -> Result<(), DatabaseError> {
        runs::insert_run(&self.conn, run, partition, started_at)
    }

    fn end_run(
        &mut self,
        run: RunId,
        ending: RunEnding,
        ended_at: Option<Timestamp>,
    ) -> Result<(), DatabaseError> {
        runs::end_run(&self.conn, run, ending, ended_at)
    }

    fn find_run(&mut self, run: RunId) -> Result<Option<StoredRun>, DatabaseError> {
        runs::find_run(&self.conn, run)
    }

    fn find_open_run(&mut self, partition: PartitionId) -> Result<Option<RunId>, DatabaseError> {
        runs::find_open_run(&self.conn, partition)
    }

    fn open_runs(&mut self) -> Result<Vec<(PartitionId, RunId)>, DatabaseError> {
        runs::open_runs(&self.conn)
    }

    fn runs(
        &mut self,
        partition: PartitionId,
        page: &PageRequest<'_, RunId>,
    ) -> Result<RunPage, DatabaseError> {
        runs::read_runs(&self.conn, partition, page)
    }

    fn jobs(
        &mut self,
        partition: PartitionId,
        rule: RuleId,
        which: WhichJobs<'_>,
    ) -> Result<Vec<StoredJob>, DatabaseError> {
        runs::read_jobs(&self.conn, partition, self.require_schema()?, rule, which)
    }

    fn attempts(
        &mut self,
        partition: PartitionId,
        of: AttemptsOf<'_>,
        page: &PageRequest<'_, AttemptId>,
    ) -> Result<AttemptEntryPage, DatabaseError> {
        runs::read_attempts(&self.conn, self.require_schema()?, partition, of, page)
    }

    fn observations(
        &mut self,
        rule: RuleId,
        attempts: &[AttemptId],
    ) -> Result<Vec<Vec<Observation>>, DatabaseError> {
        runs::read_observations(&self.conn, self.require_schema()?, rule, attempts)
    }

    fn before_attempts(
        &mut self,
        attempts: &[AttemptId],
    ) -> Result<Vec<BeforeAttempt>, DatabaseError> {
        runs::before_attempts(&self.conn, attempts)
    }

    fn insert_attempts(&mut self, attempts: &NewAttempts<'_>) -> Result<(), DatabaseError> {
        runs::insert_attempts(&self.conn, attempts)
    }

    fn open_attempts(&mut self, run: RunId) -> Result<Vec<AttemptId>, DatabaseError> {
        runs::open_attempts(&self.conn, run)
    }

    fn stopped_attempts(
        &mut self,
        partition: PartitionId,
    ) -> Result<Vec<AttemptId>, DatabaseError> {
        runs::stopped_attempts(&self.conn, partition)
    }

    fn jobs_of_attempts(&mut self, attempts: &[AttemptId]) -> Result<Vec<JobId>, DatabaseError> {
        runs::jobs_of_attempts(&self.conn, attempts)
    }

    fn end_attempts(
        &mut self,
        attempts: &[(AttemptId, AttemptEnding)],
        ended_at: Option<Timestamp>,
    ) -> Result<(), DatabaseError> {
        runs::end_attempts(&self.conn, attempts, ended_at)
    }
}

/// Appends the values of a version. If it is retracted, it must have the key.
fn add_version(
    facts: &mut FactBatch,
    kind_id: KindId,
    kind: &Kind,
    version: &Version<'_>,
) -> Result<(), DatabaseError> {
    add_properties(facts, kind_id, kind, version, |_| true)
}

/// Appends only the values of the key, which the version must have.
fn add_key(
    facts: &mut FactBatch,
    kind_id: KindId,
    kind: &Kind,
    version: &Version<'_>,
) -> Result<(), DatabaseError> {
    add_properties(facts, kind_id, kind, version, |property| {
        property.role == PropertyRole::Key
    })
}

fn add_properties(
    facts: &mut FactBatch,
    kind_id: KindId,
    kind: &Kind,
    version: &Version<'_>,
    is_added: impl Fn(&Property) -> bool,
) -> Result<(), DatabaseError> {
    if !version.has_key {
        return Err(damaged(format!(
            "version {} does not have the key of its fact",
            version.meta.version_id
        )));
    }
    facts.add(RowKind::Kind(kind_id)).map_err(internal)?;
    for ((id, property), field) in properties_with_ids(&kind.properties).zip(&version.fields) {
        if is_added(property) {
            facts
                .set(id, field.value)
                .map_err(|err| damaged(format!("invalid stored value: {err}")))?;
        }
    }
    Ok(())
}

/// The columns that [`read_version`] reads, from the fact `f` and its version `v`.
fn fact_columns(kind: &Kind) -> Result<String, DatabaseError> {
    let list = |table: &str, columns: &[ColumnSpec<String>]| {
        let names: Vec<String> = names(columns)
            .map(|name| format!("{table}.{name}"))
            .collect();
        names.join(", ")
    };
    let key = list("f", &compared_columns(kind.key_properties())?);
    let columns = list("v", &version_columns(kind)?);
    Ok(format!("f.fact_id, {key}, v.version_id IS NULL, {columns}"))
}

/// Selects the facts of partition `?1` in the columns that [`read_version`] reads.
fn select_facts(schema: &Schema, kind_id: KindId, joined: Joined) -> Result<String, DatabaseError> {
    let kind = schema
        .kind(kind_id)
        .ok_or_else(|| internal(format!("unknown kind id: {}", kind_id.0)))?;
    let source = JoinedFacts::new(schema, kind_id, joined, Reads::Some)?;
    Ok(format!(
        "{}SELECT {}
{}
WHERE f.partition_id = ?1",
        source.with,
        fact_columns(kind)?,
        source.facts_first()
    ))
}

/// Selects like [`select_facts`], but the current versions that rule `?2` output for anchor `?3` and that
/// are not retracted.
fn select_facts_output_by(kind_id: KindId, kind: &Kind) -> Result<String, DatabaseError> {
    // Another join could start with the facts, and so read the whole partition.
    Ok(format!(
        "SELECT {}
         FROM {} v
         CROSS JOIN {} f ON f.fact_id = v.fact_id
         WHERE f.partition_id = ?1 AND v.made_by_rule = ?2 AND v.made_by_anchor_id = ?3
             AND v.is_current = 1 AND v.retracted IS NOT 1",
        fact_columns(kind)?,
        kind_versions_table(kind_id),
        kind_facts_table(kind_id)
    ))
}

/// Selects the current facts in partition `?1` that meet `conditions`, and who made them. Each condition
/// compares with one of the parameters after it.
fn select_matches(
    schema: &Schema,
    kind_id: KindId,
    kind: &Kind,
    conditions: &[(PropertyId, Comparison)],
) -> Result<String, DatabaseError> {
    let compared = (2_usize..)
        .zip(conditions)
        .map(|(param, &(id, comparison))| {
            let column = compared_column(id, require_property(kind, id)?)?.0;
            let operator = match comparison {
                Comparison::Equal => "IS",
                Comparison::NotEqual => "IS NOT",
            };
            Ok(format!(" AND v.{column} {operator} ?{param}"))
        })
        .collect::<Result<String, DatabaseError>>()?;
    // Starts with the versions, which have an index for these properties. A retracted version has only
    // its key.
    let source = JoinedFacts::new(schema, kind_id, Joined::Counted, Reads::Some)?;
    Ok(format!(
        "{}SELECT f.fact_id, v.retracted IS NOT 0 AS is_damaged, v.version_id,
    v.attempt_id, v.made_by_rule, v.made_by_anchor_id, m.run_id
{}
LEFT JOIN facts_attempts m ON m.attempt_id = v.attempt_id
WHERE v.partition_id = ?1 AND v.is_current = 1 AND v.retracted IS NOT 1{compared}
ORDER BY f.fact_id ASC",
        source.with,
        source.versions_first()
    ))
}

fn require_property(kind: &Kind, id: PropertyId) -> Result<&Property, DatabaseError> {
    kind.property(id)
        .ok_or_else(|| internal(format!("unknown property id: {}", id.0)))
}

/// The parameters are those of [`version_params`].
fn insert_version_sql(kind_id: KindId, kind: &Kind) -> Result<String, DatabaseError> {
    Ok(insert_sql(
        &kind_versions_table(kind_id),
        [],
        &version_columns(kind)?,
    ))
}

/// Inserts a row with a parameter for each column: first `ids`, then `columns`.
fn insert_sql<const N: usize>(
    table: &str,
    ids: [&str; N],
    columns: &[ColumnSpec<String>],
) -> String {
    let mut names = ids.to_vec();
    names.extend(columns.iter().map(|(name, _, _)| name.as_str()));
    format!(
        "INSERT INTO {table} ({}) VALUES ({})",
        names.join(", "),
        vec!["?"; names.len()].join(", ")
    )
}

/// Adds a condition on `table` for each column. The first compares with the parameter
/// `first_param`.
fn key_condition(table: &str, key: &[ColumnSpec<String>], first_param: usize) -> String {
    (first_param..)
        .zip(key)
        .map(|(param, (name, _, _))| format!(" AND {table}.{name} = ?{param}"))
        .collect::<Vec<_>>()
        .concat()
}

fn version_params(
    kind: &Kind,
    partition: PartitionId,
    version: &NewVersion<'_>,
) -> Result<Vec<SqlValue>, DatabaseError> {
    let fields = match version.content {
        VersionContent::Values(row) | VersionContent::Retraction(Some(row)) => {
            fields_of_row(kind, row)?
        }
        VersionContent::Retraction(None) => vec![Field::MISSING; kind.properties.len()],
    };
    let meta = VersionMeta {
        version_id: version.version.0,
        fact_id: version.fact.0,
        partition_id: partition.0,
        retracted: matches!(version.content, VersionContent::Retraction(_)),
        note: version.note,
        recorded_at: version.recorded_at.0,
        made_by: version.made_by,
        joined: version.joined.0,
        jobs_version: version.jobs_version.map(|version| version.0),
    };
    let integrity = hash_version(meta, &version.key, &fields)?;
    let is_current = 1;
    let mut sql_params = vec![
        SqlValue::Integer(meta.version_id),
        SqlValue::Integer(meta.fact_id),
        SqlValue::Integer(meta.partition_id),
        SqlValue::Integer(i64::from(meta.retracted)),
        SqlValue::Text(meta.note.to_owned()),
        SqlValue::Integer(meta.recorded_at),
        optional_integer(meta.made_by.map(|made_by| made_by.attempt.0)),
        optional_integer(meta.made_by.map(|made_by| i64::from(made_by.job.rule.0))),
        optional_integer(meta.made_by.map(|made_by| made_by.job.anchor.0)),
        SqlValue::Integer(is_current),
        SqlValue::Integer(meta.joined),
        optional_integer(meta.jobs_version),
        SqlValue::Blob(integrity.0.to_vec()),
    ];
    for ((id, property), field) in properties_with_ids(&kind.properties).zip(&fields) {
        push_field_params(id, property, *field, &mut sql_params)?;
    }
    Ok(sql_params)
}

fn optional_integer(value: Option<i64>) -> SqlValue {
    value.map_or(SqlValue::Null, SqlValue::Integer)
}

/// A fact and one of its versions.
struct Version<'a> {
    fact: FactId,
    key: Vec<Fingerprint>,
    meta: VersionMeta<'a>,
    /// One for each property. If the version is retracted, only those of the key can have values.
    fields: Vec<Field<'a>>,
    /// Whether `fields` has the key.
    has_key: bool,
}

impl Version<'_> {
    fn field(&self, id: PropertyId) -> Result<&Field<'_>, DatabaseError> {
        usize::try_from(id.0)
            .ok()
            .and_then(|index| self.fields.get(index))
            .ok_or_else(|| internal(format!("unknown property id: {}", id.0)))
    }

    fn into_stored_fact(self) -> StoredFact {
        let content = if self.meta.retracted {
            StoredContent::Retracted
        } else {
            StoredContent::Present(
                self.fields
                    .into_iter()
                    .map(Field::to_stored_value)
                    .collect(),
            )
        };
        StoredFact {
            fact: self.fact,
            key: self.key,
            version: Some(StoredVersion {
                content,
                made_by: self.meta.made_by.map(|made_by| made_by.job),
                joined: SaveNumber(self.meta.joined),
                jobs_version: self.meta.jobs_version.map(VersionId),
            }),
        }
    }
}

/// Reads the columns of [`fact_columns`]. An input fact must have a version.
fn read_fact(
    columns: &mut Columns<'_>,
    partition: PartitionId,
    schema: &Schema,
    kind_id: KindId,
) -> Result<StoredFact, DatabaseError> {
    let row = read_fact_and_version(columns, partition, schema, kind_id)?;
    match row.version {
        Some(version) => Ok(version.into_stored_fact()),
        None if is_derived(schema, kind_id) => Ok(StoredFact {
            fact: row.fact,
            key: row.key,
            version: None,
        }),
        None => Err(no_version(row.fact)),
    }
}

/// Reads the columns of [`fact_columns`] when there must be a version.
fn read_version<'a>(
    columns: &mut Columns<'a>,
    partition: PartitionId,
    schema: &Schema,
    kind_id: KindId,
) -> Result<Version<'a>, DatabaseError> {
    let row = read_fact_and_version(columns, partition, schema, kind_id)?;
    row.version.ok_or_else(|| no_version(row.fact))
}

fn no_version(fact: FactId) -> DatabaseError {
    damaged(format!("fact {} is missing its current version", fact.0))
}

struct FactRow<'a> {
    fact: FactId,
    key: Vec<Fingerprint>,
    version: Option<Version<'a>>,
}

/// Reads the columns of [`fact_columns`] and checks their integrity.
fn read_fact_and_version<'a>(
    columns: &mut Columns<'a>,
    partition: PartitionId,
    schema: &Schema,
    kind_id: KindId,
) -> Result<FactRow<'a>, DatabaseError> {
    let kind = schema
        .kind(kind_id)
        .ok_or_else(|| internal(format!("unknown kind id: {}", kind_id.0)))?;
    let fact_id = columns.integer("fact_id")?;
    let key = read_key(columns, kind)?;
    if columns.integer("version_id IS NULL")? != 0 {
        return Ok(FactRow {
            fact: FactId(fact_id),
            key,
            version: None,
        });
    }

    let version_id = columns.integer("version_id")?;
    let read_flag = |columns: &mut Columns<'_>, name: &str| match columns.integer(name)? {
        0 => Ok(false),
        1 => Ok(true),
        other => Err(damaged(format!(
            "version {version_id} has invalid {name} flag {other}"
        ))),
    };
    let version_fact = columns.integer("fact_id")?;
    let partition_id = columns.integer("partition_id")?;
    let retracted = read_flag(columns, "retracted")?;
    let note = columns.text("note")?;
    let recorded_at = columns.integer("recorded_at")?;
    let made_by = runs::read_made_by(columns)?;
    read_flag(columns, "is_current")?;
    let meta = VersionMeta {
        version_id,
        fact_id: version_fact,
        partition_id,
        retracted,
        note,
        recorded_at,
        made_by,
        joined: columns.integer("joined")?,
        jobs_version: columns.optional_integer("jobs_version")?,
    };
    let integrity = columns.hash("integrity")?;
    let fields = kind
        .properties
        .iter()
        .map(|property| read_field(columns, property))
        .collect::<Result<Vec<_>, _>>()?;

    if meta.fact_id != fact_id {
        return Err(damaged(format!(
            "version {version_id} of fact {} was found for fact {fact_id}",
            meta.fact_id
        )));
    }
    if meta.partition_id != partition.0 {
        return Err(damaged(format!(
            "version {version_id} belongs to partition {}, expected {}",
            meta.partition_id, partition.0
        )));
    }
    let has_key = check_values(kind, &meta, &fields)?;
    if hash_version(meta, &key, &fields)? != integrity {
        return Err(damaged(format!(
            "integrity check failed for version {version_id}"
        )));
    }
    if has_key && key_of_fields(kind, &fields)? != key {
        return Err(damaged(format!(
            "the key of fact {fact_id} does not match the key in version {version_id}"
        )));
    }

    if let Some(made_by) = meta.made_by {
        check_maker(schema, kind_id, fact_id, made_by.job.rule)?;
    }

    Ok(FactRow {
        fact: FactId(fact_id),
        key: key.clone(),
        version: Some(Version {
            fact: FactId(fact_id),
            key,
            meta,
            fields,
            has_key,
        }),
    })
}

/// Checks which properties of a version have values, and returns whether those of the key do. A
/// retracted version has either only the key, or nothing.
fn check_values(
    kind: &Kind,
    meta: &VersionMeta<'_>,
    fields: &[Field<'_>],
) -> Result<bool, DatabaseError> {
    let has_key = !meta.retracted
        || kind.properties.iter().zip(fields).any(|(property, field)| {
            property.role == PropertyRole::Key && field.value != Value::Missing
        });
    for (property, field) in kind.properties.iter().zip(fields) {
        let is_missing = field.value == Value::Missing;
        let must_be_missing = match property.role {
            PropertyRole::Key => !has_key,
            PropertyRole::Required | PropertyRole::Optional => meta.retracted,
        };
        if must_be_missing && !is_missing {
            return Err(damaged(format!(
                "retracted version {} has a value for property '{}'",
                meta.version_id, property.name
            )));
        }
        if !must_be_missing && is_missing && property.role != PropertyRole::Optional {
            return Err(damaged(format!(
                "version {} is missing property '{}'",
                meta.version_id, property.name
            )));
        }
    }
    Ok(has_key)
}

#[cfg(test)]
mod tests {
    use facts_core::{
        Cardinality, Condition, ImplementationVersion, Keep, PropertyType, SearchedValue,
    };

    use rusqlite::StatementStatus;

    use super::*;

    #[test]
    fn windows_paths_get_their_usual_form() {
        let usual = |path: &str| without_verbatim_prefix(path.into());
        assert_eq!(usual("/theses.db"), Path::new("/theses.db"));
        if cfg!(windows) {
            assert_eq!(usual(r"\\?\C:\theses.db"), Path::new(r"C:\theses.db"));
            assert_eq!(usual(r"\\?\UNC\pc\a\b.db"), Path::new(r"\\pc\a\b.db"));
            let only_verbatim = r"\\?\C:\a.\b.db";
            assert_eq!(usual(only_verbatim), Path::new(only_verbatim));
        }
    }

    #[test]
    fn the_outputs_of_a_job_are_found_by_index() -> Result<(), Box<dyn std::error::Error>> {
        facts_test_support::init_sqlite()?;
        let mut schema = Schema::default();
        let kind_id = schema.add_kind("page")?;
        let key = facts_test_support::prop(
            "number",
            PropertyType::Integer,
            Keep::Value,
            PropertyRole::Key,
        );
        schema.add_property(kind_id, key)?;
        let kind = schema.kind(kind_id).ok_or("no kind")?;
        let conn = Connection::open_in_memory()?;
        schema_sql::create_tables(&conn, &schema)?;

        let sql = select_facts_output_by(kind_id, kind)?;
        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
            .query_map(params![1, 0, 1], |row| row.get("detail"))?
            .collect::<Result<_, _>>()?;
        let plan = plan.join(" | ");
        assert!(
            plan.contains(
                "INDEX facts_idx_k0_versions_job (made_by_rule=? AND made_by_anchor_id=?)"
            ),
            "{plan}"
        );
        // This would read the whole partition.
        assert!(!plan.contains("(partition_id=?)"), "{plan}");
        assert!(!plan.contains("SCAN"), "{plan}");
        Ok(())
    }

    #[test]
    fn lookups_search_an_index() -> Result<(), Box<dyn std::error::Error>> {
        facts_test_support::init_sqlite()?;
        let mut schema = Schema::default();
        let kind_id = schema.add_kind("page")?;
        for (name, role) in [("a", PropertyRole::Key), ("b", PropertyRole::Optional)] {
            let property = facts_test_support::prop(name, PropertyType::Text, Keep::Value, role);
            schema.add_property(kind_id, property)?;
        }
        let split = schema.add_rule("split", ImplementationVersion(1))?;
        schema.add_output(split, kind_id, Cardinality::Many)?;
        let rule = schema.add_rule("read", ImplementationVersion(1))?;
        let value = facts_test_support::fp(Value::Text("x"))?;
        let equal = |id| (PropertyId(id), Comparison::Equal);
        let not_equal = |id| (PropertyId(id), Comparison::NotEqual);
        let searches = [
            (vec![], "lookup (partition_id=?)"),
            (vec![equal(1)], "lookup_p1 (partition_id=? AND p1_fp=?)"),
            (
                vec![equal(1), not_equal(0)],
                "lookup_p1 (partition_id=? AND p1_fp=?)",
            ),
            (
                vec![equal(1), equal(0)],
                "lookup_p0_p1 (partition_id=? AND p0_fp=? AND p1_fp=?)",
            ),
        ];
        for (name, (conditions, _)) in ["none", "b", "b and not a", "both"].iter().zip(&searches) {
            let input = schema.add_lookup(rule, name, kind_id)?;
            for &(property, comparison) in conditions {
                let condition = Condition {
                    property,
                    comparison,
                    value: SearchedValue::Constant(Some(value)),
                };
                schema.add_condition(rule, input, condition)?;
            }
        }
        let conn = Connection::open_in_memory()?;
        schema_sql::create_tables(&conn, &schema)?;

        let kind = schema.kind(kind_id).ok_or("no kind")?;
        for (conditions, expected) in searches {
            let sql = select_matches(&schema, kind_id, kind, &conditions)?;
            let plan: Vec<String> = conn
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                .query_map(
                    params_from_iter(std::iter::repeat_n(0, conditions.len().saturating_add(1))),
                    |row| row.get("detail"),
                )?
                .collect::<Result<_, _>>()?;
            let plan = plan.join(" | ");
            assert!(
                plan.contains(&format!("INDEX facts_idx_k0_versions_{expected}")),
                "{plan}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_manual_entry_is_found_by_its_fact() -> Result<(), Box<dyn std::error::Error>> {
        facts_test_support::init_sqlite()?;
        let mut schema = Schema::default();
        let kind_id = schema.add_kind("page")?;
        let key = facts_test_support::prop(
            "number",
            PropertyType::Integer,
            Keep::Value,
            PropertyRole::Key,
        );
        schema.add_property(kind_id, key)?;
        let rule = schema.add_rule("split", ImplementationVersion(1))?;
        schema.add_output(rule, kind_id, Cardinality::Many)?;
        let conn = Connection::open_in_memory()?;
        schema_sql::create_tables(&conn, &schema)?;

        for joined in [Joined::Counted, Joined::ByHand] {
            let sql = format!(
                "EXPLAIN QUERY PLAN {}",
                select_facts(&schema, kind_id, joined)?
            );
            let plan: Vec<String> = conn
                .prepare(&sql)?
                .query_map([1], |row| row.get("detail"))?
                .collect::<Result<_, _>>()?;
            let plan = plan.join(" | ");
            assert!(plan.contains("(fact_id=?"), "{plan}");
            // This would read all manual entries of the kind.
            assert!(!plan.contains("(made_by_rule=?)"), "{plan}");
        }
        Ok(())
    }

    #[test]
    fn a_statement_is_planned_once() -> Result<(), Box<dyn std::error::Error>> {
        facts_test_support::init_sqlite()?;
        let mut schema = Schema::default();
        let kind_id = schema.add_kind("page")?;
        for (name, role) in [("a", PropertyRole::Key), ("b", PropertyRole::Optional)] {
            let property = facts_test_support::prop(name, PropertyType::Text, Keep::Value, role);
            schema.add_property(kind_id, property)?;
        }
        let split = schema.add_rule("split", ImplementationVersion(1))?;
        schema.add_output(split, kind_id, Cardinality::Many)?;
        let mut database = SqliteDatabase::open(&OpenOptions {
            path: ":memory:",
            password: "",
            vfs: None,
            mode: OpenMode::OpenOrCreate,
            busy_timeout: Duration::ZERO,
        })?;
        database.create_tables(&schema)?;
        let kind = schema.kind(kind_id).ok_or("no kind")?;
        let sql = select_matches(
            &schema,
            kind_id,
            kind,
            &[(PropertyId(1), Comparison::Equal)],
        )?;
        let mut statement = database.conn.prepare(&sql)?;
        for value in [1, 2, 3] {
            let found = read_rows(&mut statement, params![1, value], |_| Ok(()))?;
            assert_eq!(found, []);
        }
        assert_eq!(statement.get_status(StatementStatus::RePrepare), 0);
        Ok(())
    }

    #[test]
    fn busy_timeout_rounds_up_to_whole_milliseconds() -> Result<(), Box<dyn std::error::Error>> {
        facts_test_support::init_sqlite()?;
        let max_ms = u64::from(i32::MAX.unsigned_abs());
        let cases = [
            (Duration::ZERO, 0),
            (Duration::from_nanos(1), 1),
            (Duration::from_micros(999), 1),
            (Duration::from_millis(1), 1),
            (
                Duration::from_millis(1).saturating_add(Duration::from_nanos(1)),
                2,
            ),
            (
                Duration::from_millis(max_ms).saturating_sub(Duration::from_nanos(1)),
                i32::MAX,
            ),
            (Duration::from_millis(max_ms), i32::MAX),
        ];
        for (timeout, expected_ms) in cases {
            let db = SqliteDatabase::open(&OpenOptions {
                path: ":memory:",
                password: "",
                vfs: None,
                mode: OpenMode::OpenOrCreate,
                busy_timeout: timeout,
            })?;
            let actual: i32 = db
                .conn
                .query_row("PRAGMA busy_timeout;", [], |row| row.get(0))?;
            assert_eq!(actual, expected_ms, "for {timeout:?}");
        }
        Ok(())
    }
}

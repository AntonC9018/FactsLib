//! The tables and queries of the engine in SQLite.

#![forbid(unsafe_code)]

mod columns;
mod encoding;
mod error;
mod filter;
mod orphans;
mod runs;
mod schema_sql;

use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use facts_core::{
    AnchorId, AttemptEnding, AttemptId, Database, DatabaseError, FactBatch, FactId, Filter,
    Fingerprint, Hash, JobId, Kind, KindId, NewAttempts, NewVersion, Page, PartitionId, Projection,
    PropertyId, PropertyRole, RowKind, RuleId, RunEnding, RunId, Schema, StoredContent, StoredFact,
    StoredJob, StoredRun, Timestamp, Value, VersionContent, hash_projection, properties_with_ids,
};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OpenFlags, params, params_from_iter};

use crate::columns::{Columns, execute, for_each_row, query, read_rows};
use crate::encoding::{
    Field, VersionMeta, fields_of_row, hash_version, key_of_fields, key_params, push_field_params,
    push_key_params, read_field, read_key,
};
use crate::error::{damaged, internal, map_sqlite_error};
use crate::filter::compile_filter;
use crate::orphans::{not_orphaned, outputs};
use crate::schema_sql::{
    ColumnSpec, compared_columns, kind_facts_table, kind_versions_table, version_columns,
};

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
        conn.execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(map_sqlite_error)?;
        if options.path != IN_MEMORY {
            conn.execute_batch("PRAGMA journal_mode = WAL;")
                .map_err(map_sqlite_error)?;
        }

        Ok(Self {
            conn,
            engine_folder: engine_folder_of(options)?,
            schema: None,
            schema_before_transaction: None,
        })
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
    let mut folder = std::fs::canonicalize(path)
        .or_else(|error| {
            // A VFS may keep the database somewhere else. Then there is only its name.
            if error.kind() == ErrorKind::NotFound && options.vfs.is_some() {
                std::path::absolute(path)
            } else {
                Err(error)
            }
        })
        .map_err(|error| refused(&format!("the path cannot be resolved: {error}")))?
        .into_os_string();
    folder.push(".facts");
    Ok(Some(folder.into()))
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

/// An error for options that cannot be used, found before SQLite was called.
fn refused(message: &str) -> DatabaseError {
    DatabaseError::Failed {
        code: 0,
        message: message.to_owned(),
    }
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
        mut read: impl FnMut(&CurrentVersion<'_>) -> Result<(), DatabaseError>,
    ) -> Result<(), DatabaseError> {
        let schema = self.require_schema()?;
        let kind = self.require_kind(kind_id)?;
        let sql = format!("{} AND f.fact_id = ?2", select_facts(kind_id, kind)?);
        let mut statement = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        for id in ids {
            let mut is_found = false;
            for_each_row(&mut statement, params![partition.0, id.0], |mut columns| {
                let version = read_current_version(&mut columns, partition, schema, kind_id)?;
                if version.retracted {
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
        let first = schema_sql::read_next_id(&self.conn)?;
        let next = first
            .checked_add(i64::from(count))
            .ok_or_else(|| damaged("next_id overflow"))?;
        if count > 0 {
            execute(
                &self.conn,
                "UPDATE facts_meta SET int_value = ?1 WHERE key = 'next_id'",
                params![next],
            )?;
        }
        Ok(first)
    }

    fn facts_by_key(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        keys: &[&[Fingerprint]],
    ) -> Result<Vec<Option<StoredFact>>, DatabaseError> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let schema = self.require_schema()?;
        let kind = self.require_kind(kind_id)?;
        let key_props: Vec<_> = kind
            .key_properties()
            .map(|(_, property)| property)
            .collect();
        let sql = format!(
            "{}{}",
            select_facts(kind_id, kind)?,
            key_condition("f", &compared_columns(kind.key_properties())?, 2)
        );
        let mut statement = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        let mut params = Vec::with_capacity(key_props.len().saturating_add(1));
        keys.iter()
            .map(|key| {
                params.clear();
                params.push(SqlValue::Integer(partition.0));
                push_key_params(&key_props, key, &mut params)?;
                let mut found =
                    read_rows(&mut statement, params_from_iter(&params), |mut columns| {
                        Ok(
                            read_current_version(&mut columns, partition, schema, kind_id)?
                                .into_stored_fact(),
                        )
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

    fn facts_of_kind(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
    ) -> Result<Vec<StoredFact>, DatabaseError> {
        let schema = self.require_schema()?;
        let kind = self.require_kind(kind_id)?;
        let sql = format!("{} ORDER BY f.fact_id ASC", select_facts(kind_id, kind)?);
        query(&self.conn, &sql, params![partition.0], |mut columns| {
            Ok(read_current_version(&mut columns, partition, schema, kind_id)?.into_stored_fact())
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
        let kind = self.require_kind(kind_id)?;
        let sql = select_facts_output_by(kind_id, kind)?;
        let mut statement = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        let mut facts = Vec::new();
        for anchor in anchors {
            facts.extend(read_rows(
                &mut statement,
                params![partition.0, rule.0, anchor.0],
                |mut columns| {
                    let version = read_current_version(&mut columns, partition, schema, kind_id)?;
                    Ok(version.into_stored_fact())
                },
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
        let select_key_cols = key_cols
            .iter()
            .map(|(name, _, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let mut select_fact_key = prepare(&format!(
            "SELECT {select_key_cols} FROM {facts_table}
             WHERE fact_id = ?1 AND partition_id = ?2"
        ))?;
        let mut insert_version = prepare(&insert_version_sql(kind_id, kind)?)?;
        let mut update_fact = prepare(&format!(
            "UPDATE {facts_table} SET current_version_id = ?1
             WHERE fact_id = ?2 AND partition_id = ?3"
        ))?;
        let mut fact_params = Vec::with_capacity(key_props.len().saturating_add(2));

        for version in versions {
            let meta = VersionMeta {
                version_id: version.version.0,
                fact_id: version.fact.0,
                partition_id: partition.0,
                retracted: matches!(version.content, VersionContent::Retraction),
                note: version.note,
                recorded_at: version.recorded_at.0,
                made_by: version.made_by,
            };
            let is_new_fact = meta.fact_id == meta.version_id;
            let (key, fields) = match version.content {
                VersionContent::Values(row) => {
                    let fields = fields_of_row(kind, row)?;
                    let key = key_of_fields(kind, &fields)?;
                    if is_new_fact {
                        fact_params.clear();
                        fact_params.push(SqlValue::Integer(meta.fact_id));
                        fact_params.push(SqlValue::Integer(meta.partition_id));
                        push_key_params(&key_props, &key, &mut fact_params)?;
                        insert_fact
                            .execute(params_from_iter(&fact_params))
                            .map_err(map_sqlite_error)?;
                    }
                    (key, fields)
                }
                VersionContent::Retraction => {
                    if is_new_fact {
                        return Err(internal("cannot create a new fact as retracted"));
                    }
                    let mut keys = read_rows(
                        &mut select_fact_key,
                        params![meta.fact_id, meta.partition_id],
                        |mut columns| read_key(&mut columns, kind),
                    )?;
                    let key = keys.pop().ok_or_else(|| {
                        damaged(format!("cannot retract missing fact {}", meta.fact_id))
                    })?;
                    (key, vec![Field::MISSING; kind.properties.len()])
                }
            };
            insert_version
                .execute(params_from_iter(version_params(kind, meta, &key, &fields)?))
                .map_err(map_sqlite_error)?;
            let updated = update_fact
                .execute(params![meta.version_id, meta.fact_id, meta.partition_id])
                .map_err(map_sqlite_error)?;
            if updated != 1 {
                return Err(damaged(format!(
                    "failed to update current_version_id for fact {}",
                    meta.fact_id
                )));
            }
        }

        Ok(())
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
        check_cancelled(cancelled)?;
        let schema = self.require_schema()?;
        let kind = self.require_kind(kind_id)?;
        let max_rows_usize = usize::try_from(max_rows).map_err(internal)?;

        let mut sql_params = vec![SqlValue::Integer(partition.0)];
        let after = match after {
            Some(after) => {
                sql_params.push(SqlValue::Integer(after.0));
                format!(" AND f.fact_id > ?{}", sql_params.len())
            }
            None => String::new(),
        };
        let filter = match filter {
            Some(filter) => format!(" AND {}", compile_filter(kind, filter, &mut sql_params)?),
            None => String::new(),
        };
        let not_orphaned = not_orphaned(schema, kind_id, "v");
        // One more row tells whether there is another page.
        sql_params.push(SqlValue::Integer(i64::from(max_rows).saturating_add(1)));
        // Facts without a valid version stay in the result, so that reading them reports damage.
        let sql = format!(
            "{}{after}
             AND (v.version_id IS NULL OR (v.retracted IS NOT 1{filter}{not_orphaned}))
             ORDER BY f.fact_id ASC LIMIT ?{}",
            select_facts(kind_id, kind)?,
            sql_params.len()
        );

        let mut facts = FactBatch::new(schema);
        let mut last_fact: Option<FactId> = None;
        let mut next_after: Option<FactId> = None;
        let mut statement = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        for_each_row(
            &mut statement,
            params_from_iter(sql_params),
            |mut columns| {
                check_cancelled(cancelled)?;
                if facts.len() == max_rows_usize {
                    next_after = last_fact;
                    return Ok(());
                }
                let version = read_current_version(&mut columns, partition, schema, kind_id)?;
                if version.retracted {
                    return Err(internal("the query returned a retracted fact"));
                }
                add_version(&mut facts, kind_id, kind, &version)?;
                last_fact = Some(version.fact);
                Ok(())
            },
        )?;

        check_cancelled(cancelled)?;
        Ok(Page { facts, next_after })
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

    fn projections(
        &mut self,
        partition: PartitionId,
        kind_id: KindId,
        projection: &Projection,
        facts: &[FactId],
    ) -> Result<Vec<Hash>, DatabaseError> {
        let kind = self.require_kind(kind_id)?;
        let properties = projection.properties(kind);
        let mut hashes = Vec::with_capacity(facts.len());
        self.read_by_id(partition, kind_id, facts, |version| {
            let values = properties
                .iter()
                .map(|&(id, property)| Ok((property, version.field(id)?.fingerprint)))
                .collect::<Result<Vec<_>, DatabaseError>>()?;
            hashes.push(hash_projection(values));
            Ok(())
        })?;
        Ok(hashes)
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

    fn jobs(
        &mut self,
        partition: PartitionId,
        rule: RuleId,
        anchors: Option<&[AnchorId]>,
    ) -> Result<Vec<StoredJob>, DatabaseError> {
        let schema = self.require_schema()?;
        let declared = schema
            .rule(rule)
            .ok_or_else(|| internal(format!("unknown rule id: {}", rule.0)))?;
        runs::read_jobs(&self.conn, partition, schema, rule, declared, anchors)
    }

    fn insert_attempts(&mut self, attempts: &NewAttempts<'_>) -> Result<(), DatabaseError> {
        let anchor = self
            .require_schema()?
            .rule(attempts.rule)
            .ok_or_else(|| internal(format!("unknown rule id: {}", attempts.rule.0)))?
            .anchor()
            .map(|(input, _)| input);
        runs::insert_attempts(&self.conn, attempts, anchor)
    }

    fn open_attempts(&mut self, run: RunId) -> Result<Vec<AttemptId>, DatabaseError> {
        runs::open_attempts(&self.conn, run)
    }

    fn end_attempts(
        &mut self,
        attempts: &[(AttemptId, AttemptEnding)],
        ended_at: Option<Timestamp>,
    ) -> Result<(), DatabaseError> {
        runs::end_attempts(&self.conn, attempts, ended_at)
    }
}

/// Appends the values of a version that is not retracted.
fn add_version(
    facts: &mut FactBatch,
    kind_id: KindId,
    kind: &Kind,
    version: &CurrentVersion<'_>,
) -> Result<(), DatabaseError> {
    facts.add(RowKind::Kind(kind_id)).map_err(internal)?;
    for ((id, _), field) in properties_with_ids(&kind.properties).zip(&version.fields) {
        facts
            .set(id, field.value)
            .map_err(|err| damaged(format!("invalid stored value: {err}")))?;
    }
    Ok(())
}

/// Selects the facts of partition `?1` with their current versions, in the columns that
/// [`read_current_version`] reads.
fn select_facts(kind_id: KindId, kind: &Kind) -> Result<String, DatabaseError> {
    let list = |table: &str, columns: &[ColumnSpec<String>]| {
        let names: Vec<String> = columns
            .iter()
            .map(|(name, _, _)| format!("{table}.{name}"))
            .collect();
        names.join(", ")
    };
    let key = list("f", &compared_columns(kind.key_properties())?);
    let columns = list("v", &version_columns(kind)?);
    Ok(format!(
        "SELECT f.fact_id, {key}, v.version_id IS NULL, {columns}
         FROM {} f
         LEFT JOIN {} v ON v.version_id = f.current_version_id
         WHERE f.partition_id = ?1",
        kind_facts_table(kind_id),
        kind_versions_table(kind_id)
    ))
}

/// Selects like [`select_facts`], but only facts that rule `?2` output for anchor `?3` and that are not
/// retracted.
fn select_facts_output_by(kind_id: KindId, kind: &Kind) -> Result<String, DatabaseError> {
    // Without the subquery, SQLite reads the whole partition instead of using the index by job.
    Ok(format!(
        "{} AND f.fact_id IN (
             SELECT fact_id FROM {} WHERE made_by_rule = ?2 AND made_by_anchor_id = ?3
         )
         AND v.made_by_rule = ?2 AND v.made_by_anchor_id = ?3 AND v.retracted IS NOT 1",
        select_facts(kind_id, kind)?,
        kind_versions_table(kind_id)
    ))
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

/// Adds a condition on `table` for each column of a key. The first compares with the parameter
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
    meta: VersionMeta<'_>,
    key: &[Fingerprint],
    fields: &[Field<'_>],
) -> Result<Vec<SqlValue>, DatabaseError> {
    let integrity = hash_version(meta, key, fields)?;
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
        SqlValue::Blob(integrity.0.to_vec()),
    ];
    for ((id, property), field) in properties_with_ids(&kind.properties).zip(fields) {
        push_field_params(id, property, *field, &mut sql_params)?;
    }
    Ok(sql_params)
}

fn optional_integer(value: Option<i64>) -> SqlValue {
    value.map_or(SqlValue::Null, SqlValue::Integer)
}

/// A fact and the content of its current version.
struct CurrentVersion<'a> {
    fact: FactId,
    made_by: Option<JobId>,
    key: Vec<Fingerprint>,
    retracted: bool,
    /// One for each property. All are missing if the fact is retracted.
    fields: Vec<Field<'a>>,
}

impl CurrentVersion<'_> {
    fn field(&self, id: PropertyId) -> Result<&Field<'_>, DatabaseError> {
        usize::try_from(id.0)
            .ok()
            .and_then(|index| self.fields.get(index))
            .ok_or_else(|| internal(format!("unknown property id: {}", id.0)))
    }

    fn into_stored_fact(self) -> StoredFact {
        StoredFact {
            fact: self.fact,
            key: self.key,
            made_by: self.made_by,
            content: if self.retracted {
                StoredContent::Retracted
            } else {
                StoredContent::Present(
                    self.fields
                        .into_iter()
                        .map(Field::to_stored_value)
                        .collect(),
                )
            },
        }
    }
}

/// Reads a row of [`select_facts`] and checks its integrity.
fn read_current_version<'a>(
    columns: &mut Columns<'a>,
    partition: PartitionId,
    schema: &Schema,
    kind_id: KindId,
) -> Result<CurrentVersion<'a>, DatabaseError> {
    let kind = schema
        .kind(kind_id)
        .ok_or_else(|| internal(format!("unknown kind id: {}", kind_id.0)))?;
    let fact_id = columns.integer("fact_id")?;
    let key = read_key(columns, kind)?;
    if columns.integer("version_id IS NULL")? != 0 {
        return Err(damaged(format!(
            "fact {fact_id} is missing its current version row"
        )));
    }

    let version_id = columns.integer("version_id")?;
    let meta = VersionMeta {
        version_id,
        fact_id: columns.integer("fact_id")?,
        partition_id: columns.integer("partition_id")?,
        retracted: match columns.integer("retracted")? {
            0 => false,
            1 => true,
            other => {
                return Err(damaged(format!(
                    "version {version_id} has invalid retracted flag {other}"
                )));
            }
        },
        note: columns.text("note")?,
        recorded_at: columns.integer("recorded_at")?,
        made_by: runs::read_made_by(columns)?,
    };
    let integrity = columns.hash("integrity")?;
    let fields = kind
        .properties
        .iter()
        .map(|property| read_field(columns, property))
        .collect::<Result<Vec<_>, _>>()?;

    if meta.fact_id != fact_id {
        return Err(damaged(format!(
            "fact {fact_id} points to version {version_id} of fact {}",
            meta.fact_id
        )));
    }
    if meta.partition_id != partition.0 {
        return Err(damaged(format!(
            "version {version_id} belongs to partition {}, expected {}",
            meta.partition_id, partition.0
        )));
    }
    for (property, field) in kind.properties.iter().zip(&fields) {
        let is_missing = field.value == Value::Missing;
        if meta.retracted && !is_missing {
            return Err(damaged(format!(
                "retracted version {version_id} has a value for property '{}'",
                property.name
            )));
        }
        if !meta.retracted && is_missing && property.role != PropertyRole::Optional {
            return Err(damaged(format!(
                "version {version_id} is missing property '{}'",
                property.name
            )));
        }
    }
    if hash_version(meta, &key, &fields)? != integrity {
        return Err(damaged(format!(
            "integrity check failed for version {version_id}"
        )));
    }
    if !meta.retracted && key_of_fields(kind, &fields)? != key {
        return Err(damaged(format!(
            "the key of fact {fact_id} does not match the key in its current version"
        )));
    }

    // Orphans are found by the rules that output the kind, so another rule would go unnoticed.
    if let Some(made_by) = meta.made_by {
        let is_maker = schema
            .rule(made_by.job.rule)
            .is_some_and(|rule| outputs(rule, kind_id));
        if !is_maker {
            return Err(damaged(format!(
                "version {version_id} was output by rule {}, which does not output its kind",
                made_by.job.rule.0
            )));
        }
    }

    Ok(CurrentVersion {
        fact: FactId(fact_id),
        made_by: meta.made_by.map(|made_by| made_by.job),
        key,
        retracted: meta.retracted,
        fields,
    })
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), DatabaseError> {
    if cancelled.load(Ordering::Acquire) {
        return Err(DatabaseError::Cancelled);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use facts_core::{Keep, PropertyType};

    use super::*;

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
        assert!(plan.contains("facts_idx_k0_versions_job"), "{plan}");
        // This would read the whole partition.
        assert!(!plan.contains("(partition_id=?)"), "{plan}");
        assert!(!plan.contains("SCAN"), "{plan}");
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

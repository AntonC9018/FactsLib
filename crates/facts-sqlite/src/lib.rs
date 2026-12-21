//! The tables and queries of the engine in SQLite.

#![forbid(unsafe_code)]

mod encoding;
mod schema_sql;

use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use facts_core::{
    Database, DatabaseError, FactBatch, FactId, Filter, Kind, KindId, NewVersion, Page,
    PartitionId, PropertyRole, RowKind, Schema, StoredContent, StoredFact, StoredValue,
    VersionContent,
};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, ErrorCode, OpenFlags, Row, params, params_from_iter};

use crate::encoding::{
    OwnedField, VersionField, VersionMeta, compile_filter, decode_key_blob, encode_key_blob,
    encode_key_from_row, extract_key_fingerprints, hash_version, property_id_from_index,
    push_field_sql_params, read_blob, read_hash, read_i64, read_opt_i64, read_owned_field,
    read_text, value_to_field,
};
use crate::schema_sql::{damaged, kind_facts_table, kind_versions_table, property_column_names};

/// Controls whether opening a SQLite database creates a missing file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenMode {
    OpenOrCreate,
    OpenExisting,
}

/// SQLite implementation of [`facts_core::Database`].
#[derive(Debug)]
pub struct SqliteDatabase {
    conn: Connection,
    schema: Option<Schema>,
    in_transaction: bool,
}

impl SqliteDatabase {
    /// Opens a SQLite database at `path` with the given `mode` and busy timeout.
    pub fn open(
        path: &str,
        password: &str,
        mode: OpenMode,
        busy_timeout_ms: u32,
    ) -> Result<Self, DatabaseError> {
        if !password.is_empty() {
            return Err(DatabaseError::Failed {
                code: 0,
                message: "SQLite encryption passwords are not supported".to_owned(),
            });
        }

        let flags = match mode {
            OpenMode::OpenOrCreate => {
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
            }
            OpenMode::OpenExisting => OpenFlags::SQLITE_OPEN_READ_WRITE,
        };
        let conn = Connection::open_with_flags(path, flags).map_err(map_sqlite_error)?;
        conn.busy_timeout(Duration::from_millis(u64::from(busy_timeout_ms)))
            .map_err(map_sqlite_error)?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(map_sqlite_error)?;
        if path != ":memory:" {
            conn.execute_batch("PRAGMA journal_mode = WAL;")
                .map_err(map_sqlite_error)?;
        }

        Ok(Self {
            conn,
            schema: None,
            in_transaction: false,
        })
    }

    fn require_schema(&self) -> Result<&Schema, DatabaseError> {
        self.schema.as_ref().ok_or_else(|| DatabaseError::Failed {
            code: 0,
            message: "schema has not been loaded".to_owned(),
        })
    }

    fn require_kind(&self, kind: KindId) -> Result<(usize, &Kind), DatabaseError> {
        let schema = self.require_schema()?;
        let index = usize::try_from(kind.0).map_err(|err| DatabaseError::Failed {
            code: 0,
            message: format!("invalid kind id {}: {err}", kind.0),
        })?;
        let kind_schema = schema
            .kinds()
            .get(index)
            .ok_or_else(|| DatabaseError::Failed {
                code: 0,
                message: format!("unknown kind id: {}", kind.0),
            })?;
        Ok((index, kind_schema))
    }
}

impl Database for SqliteDatabase {
    fn begin(&mut self) -> Result<(), DatabaseError> {
        self.conn
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(map_sqlite_error)?;
        self.in_transaction = true;
        Ok(())
    }

    fn commit(&mut self) -> Result<(), DatabaseError> {
        let result = self.conn.execute_batch("COMMIT").map_err(map_sqlite_error);
        self.in_transaction = !self.conn.is_autocommit();
        result
    }

    fn roll_back(&mut self) -> Result<(), DatabaseError> {
        if !self.in_transaction || self.conn.is_autocommit() {
            self.in_transaction = false;
            return Ok(());
        }
        let result = self
            .conn
            .execute_batch("ROLLBACK")
            .map_err(map_sqlite_error);
        self.in_transaction = !self.conn.is_autocommit();
        result
    }

    fn read_schema(&mut self) -> Result<Option<Schema>, DatabaseError> {
        let schema = schema_sql::read_schema(&self.conn)?;
        self.schema.clone_from(&schema);
        Ok(schema)
    }

    fn create_tables(&mut self, schema: &Schema) -> Result<(), DatabaseError> {
        schema_sql::create_tables(&self.conn, schema)?;
        self.schema = Some(schema.clone());
        Ok(())
    }

    fn find_partition(&mut self, key: &FactBatch) -> Result<Option<PartitionId>, DatabaseError> {
        let schema = self.require_schema()?;
        let key_blob = encode_partition_key(schema, key)?;
        let mut stmt = self
            .conn
            .prepare("SELECT partition_id FROM facts_partitions WHERE key_blob = ?1")
            .map_err(map_sqlite_error)?;
        let mut rows = stmt.query(params![key_blob]).map_err(map_sqlite_error)?;
        let Some(row) = rows.next().map_err(map_sqlite_error)? else {
            return Ok(None);
        };
        let id = read_i64(row, &mut 0, "partition_id")?;
        Ok(Some(PartitionId(id)))
    }

    fn insert_partition(&mut self, id: PartitionId, key: &FactBatch) -> Result<(), DatabaseError> {
        let schema = self.require_schema()?;
        let key_blob = encode_partition_key(schema, key)?;
        self.conn
            .execute(
                "INSERT INTO facts_partitions (partition_id, key_blob) VALUES (?1, ?2)",
                params![id.0, key_blob],
            )
            .map_err(map_sqlite_error)?;
        Ok(())
    }

    fn take_ids(&mut self, count: u32) -> Result<i64, DatabaseError> {
        let current = {
            let mut stmt = self
                .conn
                .prepare("SELECT int_value FROM facts_meta WHERE key = 'next_id'")
                .map_err(map_sqlite_error)?;
            let mut rows = stmt.query([]).map_err(map_sqlite_error)?;
            let row = rows
                .next()
                .map_err(map_sqlite_error)?
                .ok_or_else(|| damaged("missing next_id in facts_meta".to_owned()))?;
            read_i64(row, &mut 0, "next_id")?
        };
        if current < 1 {
            return Err(damaged(format!("next_id must be >= 1, found {current}")));
        }
        let next = current
            .checked_add(i64::from(count))
            .ok_or_else(|| damaged("next_id overflow".to_owned()))?;
        if count > 0 {
            self.conn
                .execute(
                    "UPDATE facts_meta SET int_value = ?1 WHERE key = 'next_id'",
                    params![next],
                )
                .map_err(map_sqlite_error)?;
        }
        Ok(current)
    }

    fn facts_by_key(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        keys: &[facts_core::BatchRow<'_>],
    ) -> Result<Vec<Option<StoredFact>>, DatabaseError> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let (kind_index, kind_schema) = self.require_kind(kind)?;
        let facts_table = kind_facts_table(kind_index);
        let versions_table = kind_versions_table(kind_index);
        let prop_cols = collect_property_columns(kind_schema, "v.")?;
        let sql = format!(
            "SELECT f.fact_id, f.key_blob, v.version_id, v.fact_id, v.partition_id, v.retracted,
                    v.note, v.recorded_at, v.integrity{prop_cols}
             FROM {facts_table} f
             LEFT JOIN {versions_table} v ON v.version_id = f.current_version_id
             WHERE f.partition_id = ?1 AND f.key_blob = ?2"
        );
        let mut stmt = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        let mut results = Vec::with_capacity(keys.len());
        for &key_row in keys {
            let key_blob = encode_key_from_row(&kind_schema.properties, key_row, true)?;
            let mut rows = stmt
                .query(params![partition.0, key_blob])
                .map_err(map_sqlite_error)?;
            match rows.next().map_err(map_sqlite_error)? {
                Some(row) => {
                    let stored = read_stored_fact(row, partition, kind_schema)?;
                    results.push(Some(stored));
                }
                None => results.push(None),
            }
        }
        Ok(results)
    }

    fn facts_of_kind(
        &mut self,
        partition: PartitionId,
        kind: KindId,
    ) -> Result<Vec<StoredFact>, DatabaseError> {
        let (kind_index, kind_schema) = self.require_kind(kind)?;
        let facts_table = kind_facts_table(kind_index);
        let versions_table = kind_versions_table(kind_index);
        let prop_cols = collect_property_columns(kind_schema, "v.")?;
        let sql = format!(
            "SELECT f.fact_id, f.key_blob, v.version_id, v.fact_id, v.partition_id, v.retracted,
                    v.note, v.recorded_at, v.integrity{prop_cols}
             FROM {facts_table} f
             LEFT JOIN {versions_table} v ON v.version_id = f.current_version_id
             WHERE f.partition_id = ?1
             ORDER BY f.fact_id ASC"
        );
        let mut stmt = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        let mut rows = stmt.query(params![partition.0]).map_err(map_sqlite_error)?;
        let mut facts = Vec::new();
        while let Some(row) = rows.next().map_err(map_sqlite_error)? {
            facts.push(read_stored_fact(row, partition, kind_schema)?);
        }
        Ok(facts)
    }

    fn insert_versions(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        versions: &[NewVersion<'_>],
    ) -> Result<(), DatabaseError> {
        if versions.is_empty() {
            return Ok(());
        }
        let (kind_index, kind_schema) = self.require_kind(kind)?;
        let (insert_fact_sql, insert_version_sql, update_fact_sql, param_count) =
            build_insert_sql(kind_index, kind_schema)?;

        let mut insert_fact = self
            .conn
            .prepare(&insert_fact_sql)
            .map_err(map_sqlite_error)?;
        let mut insert_version = self
            .conn
            .prepare(&insert_version_sql)
            .map_err(map_sqlite_error)?;
        let mut update_fact = self
            .conn
            .prepare(&update_fact_sql)
            .map_err(map_sqlite_error)?;

        for entry in versions {
            let meta = VersionMeta {
                version_id: entry.version.0,
                fact_id: entry.fact.0,
                partition_id: partition.0,
                retracted: matches!(entry.content, VersionContent::Retraction),
                note: entry.note,
                recorded_at: entry.recorded_at.0,
            };
            let (new_fact_key, fields) = match entry.content {
                VersionContent::Values(batch_row) => {
                    let fields = extract_row_fields(kind_schema, batch_row)?;
                    let key_blob = encode_key_from_row(&kind_schema.properties, batch_row, true)?;
                    (Some(key_blob), fields)
                }
                VersionContent::Retraction => (None, Vec::new()),
            };
            let sql_params = build_version_params(kind_schema, meta, &fields, param_count)?;

            if let Some(key_blob) = new_fact_key {
                insert_fact
                    .execute(params![entry.fact.0, partition.0, key_blob])
                    .map_err(map_sqlite_error)?;
            }
            insert_version
                .execute(params_from_iter(sql_params))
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
        kind: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<Page, DatabaseError> {
        check_cancelled(cancelled)?;
        let (schema, row_kind) = (self.require_schema()?.clone(), RowKind::Kind(kind));
        let (kind_index, kind_schema) = self.require_kind(kind)?;
        let facts_table = kind_facts_table(kind_index);
        let versions_table = kind_versions_table(kind_index);
        let prop_cols = collect_property_columns(kind_schema, "v.")?;

        let mut sql_params = vec![SqlValue::Integer(partition.0)];
        let mut sql = format!(
            "SELECT f.fact_id, f.partition_id, f.key_blob, v.version_id, v.fact_id, v.partition_id,
                    v.retracted, v.note, v.recorded_at, v.integrity{prop_cols}
             FROM {facts_table} f
             LEFT JOIN {versions_table} v ON v.version_id = f.current_version_id
             WHERE f.partition_id = ?1"
        );
        if let Some(after_id) = after {
            sql_params.push(SqlValue::Integer(after_id.0));
            write!(sql, " AND f.fact_id > ?{}", sql_params.len()).map_err(|err| {
                DatabaseError::Failed {
                    code: 0,
                    message: format!("failed to format SQL query: {err}"),
                }
            })?;
        }
        sql.push_str(" AND (v.version_id IS NULL OR (v.retracted IS NOT 1");
        if let Some(filter_expr) = filter {
            sql.push_str(" AND (");
            compile_filter(kind_schema, filter_expr, &mut sql, &mut sql_params)?;
            sql.push(')');
        }
        sql.push_str("))");
        let limit = i64::from(max_rows)
            .checked_add(1)
            .ok_or_else(|| DatabaseError::Failed {
                code: 0,
                message: "max_rows limit overflow".to_owned(),
            })?;
        sql_params.push(SqlValue::Integer(limit));
        write!(sql, " ORDER BY f.fact_id ASC LIMIT ?{}", sql_params.len()).map_err(|err| {
            DatabaseError::Failed {
                code: 0,
                message: format!("failed to format SQL query: {err}"),
            }
        })?;

        let mut stmt = self.conn.prepare(&sql).map_err(map_sqlite_error)?;
        let mut rows = stmt
            .query(params_from_iter(sql_params))
            .map_err(map_sqlite_error)?;

        let mut facts = FactBatch::new(&schema);
        let max_rows_usize = usize::try_from(max_rows).map_err(|err| DatabaseError::Failed {
            code: 0,
            message: format!("max_rows exceeds usize: {err}"),
        })?;
        let mut returned: usize = 0;
        let mut last_fact_id: Option<FactId> = None;
        let mut next_after: Option<FactId> = None;

        while let Some(row) = rows.next().map_err(map_sqlite_error)? {
            check_cancelled(cancelled)?;
            if returned >= max_rows_usize {
                next_after = last_fact_id;
                break;
            }
            let mut col: usize = 0;
            let f_fact_id = read_i64(row, &mut col, "f.fact_id")?;
            let f_partition_id = read_i64(row, &mut col, "f.partition_id")?;
            if f_partition_id != partition.0 {
                return Err(damaged(format!(
                    "fact {f_fact_id} belongs to partition {f_partition_id}, expected {}",
                    partition.0
                )));
            }
            let key_blob = read_blob(row, &mut col, "f.key_blob")?;
            let version_id_opt = read_opt_i64(row, &mut col, "v.version_id")?;
            if version_id_opt.is_none() {
                return Err(damaged(format!(
                    "fact {f_fact_id} is missing its current version row"
                )));
            }
            let (fact_id, fields) = read_and_verify_version(row, 3, partition, kind_schema, true)?;
            if f_fact_id != fact_id.0 {
                return Err(damaged(format!(
                    "fact {f_fact_id} points to version belonging to fact {}",
                    fact_id.0
                )));
            }
            verify_key_blob(f_fact_id, &key_blob, kind_schema, &fields)?;
            facts
                .add(row_kind)
                .map_err(|err| damaged(err.to_string()))?;
            for (prop_index, field) in fields.iter().enumerate() {
                let prop_id = property_id_from_index(prop_index)?;
                facts
                    .set(prop_id, field.to_value())
                    .map_err(|err| damaged(format!("failed to populate batch row: {err}")))?;
            }
            last_fact_id = Some(fact_id);
            returned = returned
                .checked_add(1)
                .ok_or_else(|| damaged("returned row count overflow".to_owned()))?;
        }

        check_cancelled(cancelled)?;
        Ok(Page { facts, next_after })
    }
}

fn build_insert_sql(
    kind_index: usize,
    kind_schema: &Kind,
) -> Result<(String, String, String, usize), DatabaseError> {
    let facts_table = kind_facts_table(kind_index);
    let versions_table = kind_versions_table(kind_index);
    let mut col_names = vec![
        "version_id".to_owned(),
        "fact_id".to_owned(),
        "partition_id".to_owned(),
        "retracted".to_owned(),
        "note".to_owned(),
        "recorded_at".to_owned(),
        "integrity".to_owned(),
    ];
    for (prop_index, property) in kind_schema.properties.iter().enumerate() {
        col_names.extend(property_column_names(prop_index, property)?);
    }
    let placeholders = (1..=col_names.len())
        .map(|idx| format!("?{idx}"))
        .collect::<Vec<_>>()
        .join(", ");

    let insert_fact_sql = format!(
        "INSERT INTO {facts_table} (fact_id, partition_id, key_blob, current_version_id)
         VALUES (?1, ?2, ?3, NULL)
         ON CONFLICT(fact_id) DO NOTHING"
    );
    let insert_version_sql = format!(
        "INSERT INTO {versions_table} ({}) VALUES ({placeholders})",
        col_names.join(", ")
    );
    let update_fact_sql = format!(
        "UPDATE {facts_table} SET current_version_id = ?1 WHERE fact_id = ?2 AND partition_id = ?3"
    );
    Ok((
        insert_fact_sql,
        insert_version_sql,
        update_fact_sql,
        col_names.len(),
    ))
}

fn extract_row_fields<'a>(
    kind_schema: &Kind,
    batch_row: facts_core::BatchRow<'a>,
) -> Result<Vec<VersionField<'a>>, DatabaseError> {
    let mut fields = Vec::with_capacity(kind_schema.properties.len());
    for (prop_index, property) in kind_schema.properties.iter().enumerate() {
        let prop_id = property_id_from_index(prop_index)?;
        let value =
            batch_row
                .batch
                .get(batch_row.row, prop_id)
                .ok_or_else(|| DatabaseError::Failed {
                    code: 0,
                    message: format!("missing property slot '{}' in row", property.name),
                })?;
        fields.push(value_to_field(property, value)?);
    }
    Ok(fields)
}

fn build_version_params(
    kind_schema: &Kind,
    meta: VersionMeta<'_>,
    fields: &[VersionField<'_>],
    param_count: usize,
) -> Result<Vec<SqlValue>, DatabaseError> {
    let integrity = hash_version(meta, if meta.retracted { None } else { Some(fields) })?;
    let mut sql_params = Vec::with_capacity(param_count);
    sql_params.push(SqlValue::Integer(meta.version_id));
    sql_params.push(SqlValue::Integer(meta.fact_id));
    sql_params.push(SqlValue::Integer(meta.partition_id));
    sql_params.push(SqlValue::Integer(i64::from(meta.retracted)));
    sql_params.push(SqlValue::Text(meta.note.to_owned()));
    sql_params.push(SqlValue::Integer(meta.recorded_at));
    sql_params.push(SqlValue::Blob(integrity.0.to_vec()));

    if meta.retracted {
        for property in &kind_schema.properties {
            push_field_sql_params(property, &VersionField::Missing, &mut sql_params)?;
        }
    } else {
        for (property, field) in kind_schema.properties.iter().zip(fields.iter()) {
            push_field_sql_params(property, field, &mut sql_params)?;
        }
    }
    Ok(sql_params)
}

fn encode_partition_key(schema: &Schema, key: &FactBatch) -> Result<Vec<u8>, DatabaseError> {
    if key.is_empty() {
        return Err(DatabaseError::Failed {
            code: 0,
            message: "partition key batch is empty".to_owned(),
        });
    }
    let row = facts_core::BatchRow { batch: key, row: 0 };
    encode_key_from_row(schema.partition_properties(), row, false)
}

fn collect_property_columns(kind: &Kind, table_prefix: &str) -> Result<String, DatabaseError> {
    let mut out = String::new();
    for (prop_index, property) in kind.properties.iter().enumerate() {
        for name in property_column_names(prop_index, property)? {
            out.push_str(", ");
            out.push_str(table_prefix);
            out.push_str(&name);
        }
    }
    Ok(out)
}

fn read_stored_fact(
    row: &Row<'_>,
    expected_partition: PartitionId,
    kind: &Kind,
) -> Result<StoredFact, DatabaseError> {
    let mut col: usize = 0;
    let fact_id_raw = read_i64(row, &mut col, "fact_id")?;
    let key_blob = read_blob(row, &mut col, "key_blob")?;
    let expected_key_len = kind
        .properties
        .iter()
        .filter(|property| property.role == PropertyRole::Key)
        .count();
    let stored_key = decode_key_blob(&key_blob, expected_key_len)?;

    let version_id_opt = read_opt_i64(row, &mut col, "version_id")?;
    if version_id_opt.is_none() {
        return Err(damaged(format!(
            "fact {fact_id_raw} is missing its current version row"
        )));
    }

    // Re-read version starting from column 2 (version_id).
    let (version_fact_id, fields_opt) =
        read_and_verify_version_inner(row, 2, expected_partition, kind, false)?;
    if version_fact_id.0 != fact_id_raw {
        return Err(damaged(format!(
            "fact {fact_id_raw} points to version belonging to fact {}",
            version_fact_id.0
        )));
    }

    let content = match fields_opt {
        None => StoredContent::Retracted,
        Some(fields) => {
            verify_key_blob(fact_id_raw, &key_blob, kind, &fields)?;
            let mut stored_values: Vec<Option<StoredValue>> = Vec::with_capacity(fields.len());
            for field in &fields {
                stored_values.push(field.to_stored_value()?);
            }
            StoredContent::Present(stored_values)
        }
    };

    Ok(StoredFact {
        fact: FactId(fact_id_raw),
        key: stored_key,
        content,
    })
}

fn verify_key_blob(
    fact_id_raw: i64,
    key_blob: &[u8],
    kind: &Kind,
    fields: &[OwnedField],
) -> Result<(), DatabaseError> {
    let version_key = extract_key_fingerprints(kind, fields)?;
    let encoded_version_key = encode_key_blob(&version_key)?;
    if encoded_version_key != key_blob {
        return Err(damaged(format!(
            "fact {fact_id_raw} key_blob does not match current version key properties"
        )));
    }
    Ok(())
}

fn read_and_verify_version(
    row: &Row<'_>,
    start_col: usize,
    expected_partition: PartitionId,
    kind: &Kind,
    require_present: bool,
) -> Result<(FactId, Vec<OwnedField>), DatabaseError> {
    let (fact_id, fields_opt) =
        read_and_verify_version_inner(row, start_col, expected_partition, kind, require_present)?;
    let fields = fields_opt.ok_or_else(|| {
        damaged(format!(
            "unexpected retracted row for fact {} in current view",
            fact_id.0
        ))
    })?;
    Ok((fact_id, fields))
}

fn read_and_verify_version_inner(
    row: &Row<'_>,
    start_col: usize,
    expected_partition: PartitionId,
    kind: &Kind,
    require_present: bool,
) -> Result<(FactId, Option<Vec<OwnedField>>), DatabaseError> {
    let mut col = start_col;
    let version_id = read_i64(row, &mut col, "version_id")?;
    let fact_id = read_i64(row, &mut col, "fact_id")?;
    let partition_id = read_i64(row, &mut col, "partition_id")?;
    if partition_id != expected_partition.0 {
        return Err(damaged(format!(
            "version {version_id} belongs to partition {partition_id}, expected {}",
            expected_partition.0
        )));
    }
    let retracted = match read_i64(row, &mut col, "retracted")? {
        0 => false,
        1 => true,
        other => {
            return Err(damaged(format!(
                "version {version_id} has invalid retracted flag {other}"
            )));
        }
    };
    if require_present && retracted {
        return Err(damaged(format!(
            "version {version_id} is retracted inside current view"
        )));
    }
    let note = read_text(row, &mut col, "note")?;
    let recorded_at = read_i64(row, &mut col, "recorded_at")?;
    let stored_integrity = read_hash(row, &mut col, "integrity")?;

    let meta = VersionMeta {
        version_id,
        fact_id,
        partition_id,
        retracted,
        note: &note,
        recorded_at,
    };

    if retracted {
        let computed = hash_version(meta, None)?;
        if computed != stored_integrity {
            return Err(damaged(format!(
                "integrity check failed for retracted version {version_id}"
            )));
        }
        return Ok((FactId(fact_id), None));
    }

    let mut owned_fields = Vec::with_capacity(kind.properties.len());
    for property in &kind.properties {
        owned_fields.push(read_owned_field(row, &mut col, property)?);
    }
    let borrowed_fields: Vec<VersionField<'_>> =
        owned_fields.iter().map(OwnedField::as_field).collect();
    let computed = hash_version(meta, Some(&borrowed_fields))?;
    if computed != stored_integrity {
        return Err(damaged(format!(
            "integrity check failed for version {version_id}"
        )));
    }

    Ok((FactId(fact_id), Some(owned_fields)))
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), DatabaseError> {
    if cancelled.load(Ordering::Acquire) {
        return Err(DatabaseError::Cancelled);
    }
    Ok(())
}

pub(crate) fn map_sqlite_error(err: rusqlite::Error) -> DatabaseError {
    if let rusqlite::Error::SqliteFailure(ffi_err, msg) = err {
        if matches!(
            ffi_err.code,
            ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked
        ) {
            return DatabaseError::Busy;
        }
        if ffi_err.code == ErrorCode::OperationInterrupted {
            return DatabaseError::Cancelled;
        }
        if matches!(
            ffi_err.code,
            ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase
        ) {
            return DatabaseError::Damaged {
                what: msg.unwrap_or_else(|| ffi_err.to_string()),
            };
        }
        return DatabaseError::Failed {
            code: ffi_err.extended_code.get(),
            message: msg.unwrap_or_else(|| ffi_err.to_string()),
        };
    }
    DatabaseError::Failed {
        code: 0,
        message: err.to_string(),
    }
}

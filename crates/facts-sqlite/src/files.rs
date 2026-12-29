//! The state of the files folder, and the files that versions have.

use facts_core::{
    DatabaseError, FactId, FileMeta, FileOrigin, FilePlace, FilesId, FilesState, KindId,
    PartitionId, PropertyId, RecordedFile, RelativePath, RelativePathBuf, Schema, Timestamp,
};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, params_from_iter};

use crate::columns::{execute, query};
use crate::counting::{Joined, join_condition};
use crate::encoding::origin_params;
use crate::error::{damaged, map_sqlite_error};
use crate::schema_sql::{FILE_PLACE_COLUMNS, kind_facts_table, kind_versions_table};

pub(crate) fn read_state(conn: &Connection) -> Result<FilesState, DatabaseError> {
    let states = query(
        conn,
        "SELECT files_id, in_use FROM facts_files",
        [],
        |mut columns| {
            let id = columns
                .blob("files_id")?
                .try_into()
                .map_err(|error| damaged(format!("the id of the files is wrong: {error}")))?;
            Ok(FilesState {
                id: FilesId(id),
                in_use: columns.integer("in_use")? != 0,
            })
        },
    )?;
    match *states {
        [state] => Ok(state),
        _ => Err(damaged("facts_files does not have one row")),
    }
}

pub(crate) fn renew_id(conn: &Connection) -> Result<(), DatabaseError> {
    execute(
        conn,
        "UPDATE facts_files SET files_id = randomblob(16), in_use = 0",
        [],
    )
}

pub(crate) fn set_in_use(conn: &Connection) -> Result<(), DatabaseError> {
    execute(conn, "UPDATE facts_files SET in_use = 1", [])
}

/// Returns a condition for versions that have a file in a certain place. Its parameters start at
/// `first_param` and are those of [`place_params`].
pub(crate) fn place_condition(table: &str, property: PropertyId, first_param: usize) -> String {
    (first_param..)
        .zip(FILE_PLACE_COLUMNS)
        .map(|(param, suffix)| {
            // The path is never missing, and SQLite uses the index only if it can tell.
            let operator = if suffix == "_path" { "=" } else { "IS" };
            format!(" AND {table}p{}{suffix} {operator} ?{param}", property.0)
        })
        .collect::<Vec<_>>()
        .concat()
}

/// Returns the values of [`FILE_PLACE_COLUMNS`].
pub(crate) fn place_params(origin: FileOrigin<'_>, path: RelativePath<'_>) -> Vec<SqlValue> {
    let mut params = vec![SqlValue::Text(path.to_string())];
    params.extend(origin_params(origin));
    params
}

/// See [`facts_core::Database::current_file_paths`].
pub(crate) fn current_paths(
    conn: &Connection,
    schema: &Schema,
    partition: PartitionId,
    kind: KindId,
    property: PropertyId,
) -> Result<Vec<(FactId, RelativePathBuf)>, DatabaseError> {
    let sql = format!(
        "SELECT f.fact_id, v.p{id}_path
         FROM {} v
         CROSS JOIN {} f ON f.fact_id = v.fact_id
         WHERE v.partition_id = ?1 AND v.is_current = 1 AND v.retracted IS NOT 1
             AND v.p{id}_path IS NOT NULL AND {}
         ORDER BY f.fact_id ASC",
        kind_versions_table(kind),
        kind_facts_table(kind),
        join_condition(schema, kind, Joined::Counted)?,
        id = property.0,
    );
    query(conn, &sql, [partition.0], |mut columns| {
        let fact = FactId(columns.integer("fact_id")?);
        Ok((fact, read_path(columns.text("file")?)?))
    })
}

fn read_path(path: &str) -> Result<RelativePathBuf, DatabaseError> {
    let path = RelativePath::new(path).map_err(|error| damaged(format!("a file: {error}")))?;
    Ok(path.to_buf())
}

/// See [`facts_core::Database::recorded_files`].
pub(crate) fn recorded_files(
    conn: &Connection,
    partition: Option<PartitionId>,
    kind: KindId,
    property: PropertyId,
) -> Result<Vec<RecordedFile>, DatabaseError> {
    let versions = kind_versions_table(kind);
    // Only the facts have an index for the partition of versions that are not current.
    let (from, of_partition) = if partition.is_some() {
        (
            format!(
                "{} f CROSS JOIN {versions} v ON v.fact_id = f.fact_id",
                kind_facts_table(kind)
            ),
            " AND f.partition_id = ?1",
        )
    } else {
        (format!("{versions} v"), "")
    };
    let sql = format!(
        "SELECT DISTINCT v.fact_id, v.p{id}_path, v.p{id}_size, v.p{id}_mtime, v.p{id}_hash,
             v.p{id}_hash_again
         FROM {from}
         WHERE v.p{id}_path IS NOT NULL AND v.p{id}_index IS NOT NULL{of_partition}",
        id = property.0,
    );
    query(
        conn,
        &sql,
        params_from_iter(partition.map(|partition| partition.0)),
        |mut columns| {
            let fact = FactId(columns.integer("fact_id")?);
            let name = "file";
            let path = read_path(columns.text(name)?)?;
            let meta = FileMeta {
                size: columns.integer(name)?,
                modified_at: Timestamp(columns.integer(name)?),
                hash: columns
                    .optional_hash(name)?
                    .ok_or_else(|| damaged(format!("the file '{path}' has no hash")))?,
                hash_again: columns.integer(name)? != 0,
            };
            Ok(RecordedFile { fact, path, meta })
        },
    )
}

pub(crate) fn update_file(
    conn: &Connection,
    partition: PartitionId,
    place: &FilePlace<'_>,
    meta: &FileMeta,
) -> Result<(), DatabaseError> {
    let property = place.property;
    let mut params = vec![
        SqlValue::Integer(partition.0),
        SqlValue::Integer(meta.modified_at.0),
        SqlValue::Integer(i64::from(meta.hash_again)),
        SqlValue::Integer(meta.size),
        SqlValue::Blob(meta.hash.0.to_vec()),
    ];
    params.extend(place_params(place.origin, place.path));
    let sql = format!(
        "UPDATE {} SET p{id}_mtime = ?2, p{id}_hash_again = ?3
         WHERE partition_id = ?1 AND is_current = 1 AND p{id}_size = ?4 AND p{id}_hash = ?5{}",
        kind_versions_table(place.kind),
        place_condition("", property, 6),
        id = property.0,
    );
    conn.prepare(&sql)
        .and_then(|mut statement| statement.execute(params_from_iter(params)))
        .map(|_changed_rows| ())
        .map_err(map_sqlite_error)
}

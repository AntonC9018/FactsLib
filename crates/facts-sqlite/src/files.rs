//! The state of the files folder, and the files that versions have.

use facts_core::{
    AttemptId, ChangeSetId, DatabaseError, FileMeta, FileOrigin, FilePlace, FileWriterId, FilesId,
    FilesState, PartitionId, PropertyId, Schema,
};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, params, params_from_iter};

use crate::columns::{execute, query};
use crate::encoding::origin_params;
use crate::error::{damaged, map_sqlite_error};
use crate::schema_sql::{FILE_PLACE_COLUMNS, file_properties, kind_versions_table};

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
pub(crate) fn place_params(origin: FileOrigin<'_>, path: &str) -> Vec<SqlValue> {
    let mut params = vec![SqlValue::Text(path.to_owned())];
    params.extend(origin_params(origin));
    params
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

pub(crate) fn written_files(
    conn: &Connection,
    schema: &Schema,
) -> Result<Vec<(FileWriterId, u32)>, DatabaseError> {
    let mut files = Vec::new();
    for (kind_id, kind) in schema.kinds_with_ids() {
        for property in file_properties(kind) {
            let sql = format!(
                "SELECT p{id}_attempt, p{id}_change_set, p{id}_index FROM {}
                 WHERE is_current = 1 AND p{id}_path IS NOT NULL AND p{id}_folder IS NULL",
                kind_versions_table(kind_id),
                id = property.0,
            );
            files.extend(query(conn, &sql, params![], |mut columns| {
                let attempt = columns.optional_integer("attempt")?;
                let change_set = columns.optional_integer("change_set")?;
                let writer = match (attempt, change_set) {
                    (Some(attempt), None) => FileWriterId::Attempt(AttemptId(attempt)),
                    (None, Some(change_set)) => FileWriterId::ChangeSet(ChangeSetId(change_set)),
                    _ => return Err(damaged("a file does not say what wrote it")),
                };
                let index = u32::try_from(columns.integer("index")?)
                    .map_err(|error| damaged(format!("a file has a wrong index: {error}")))?;
                Ok((writer, index))
            })?);
        }
    }
    Ok(files)
}

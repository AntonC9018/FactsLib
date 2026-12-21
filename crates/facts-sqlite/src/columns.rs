//! Reads rows. A value of the wrong type means that the database is damaged.

use facts_core::{DatabaseError, Hash};
use rusqlite::types::{FromSqlResult, ValueRef};
use rusqlite::{Connection, Params, Row, Statement};

use crate::error::{damaged, map_sqlite_error};

/// Reads the columns of a row from first to last. The names are only for errors.
pub(crate) struct Columns<'a> {
    row: &'a Row<'a>,
    next: usize,
}

impl<'a> Columns<'a> {
    pub(crate) fn integer(&mut self, name: &str) -> Result<i64, DatabaseError> {
        self.read(name, |value| value.as_i64())
    }

    pub(crate) fn optional_integer(&mut self, name: &str) -> Result<Option<i64>, DatabaseError> {
        self.read(name, |value| value.as_i64_or_null())
    }

    pub(crate) fn text(&mut self, name: &str) -> Result<&'a str, DatabaseError> {
        self.read(name, |value| value.as_str())
    }

    pub(crate) fn optional_text(&mut self, name: &str) -> Result<Option<&'a str>, DatabaseError> {
        self.read(name, |value| value.as_str_or_null())
    }

    pub(crate) fn blob(&mut self, name: &str) -> Result<&'a [u8], DatabaseError> {
        self.read(name, |value| value.as_blob())
    }

    pub(crate) fn optional_blob(&mut self, name: &str) -> Result<Option<&'a [u8]>, DatabaseError> {
        self.read(name, |value| value.as_blob_or_null())
    }

    pub(crate) fn hash(&mut self, name: &str) -> Result<Hash, DatabaseError> {
        let bytes = self.blob(name)?;
        parse_hash(name, bytes)
    }

    pub(crate) fn optional_hash(&mut self, name: &str) -> Result<Option<Hash>, DatabaseError> {
        self.optional_blob(name)?
            .map(|bytes| parse_hash(name, bytes))
            .transpose()
    }

    fn read<T>(
        &mut self,
        name: &str,
        convert: impl FnOnce(ValueRef<'a>) -> FromSqlResult<T>,
    ) -> Result<T, DatabaseError> {
        let value = self.row.get_ref(self.next).map_err(map_sqlite_error)?;
        self.next = self.next.saturating_add(1);
        convert(value).map_err(|error| damaged(format!("column '{name}': {error}")))
    }
}

fn parse_hash(name: &str, bytes: &[u8]) -> Result<Hash, DatabaseError> {
    bytes
        .try_into()
        .map(Hash)
        .map_err(|error| damaged(format!("column '{name}' does not hold a hash: {error}")))
}

pub(crate) fn for_each_row(
    statement: &mut Statement<'_>,
    params: impl Params,
    mut read: impl FnMut(Columns<'_>) -> Result<(), DatabaseError>,
) -> Result<(), DatabaseError> {
    let mut rows = statement.query(params).map_err(map_sqlite_error)?;
    while let Some(row) = rows.next().map_err(map_sqlite_error)? {
        read(Columns { row, next: 0 })?;
    }
    Ok(())
}

pub(crate) fn read_rows<T>(
    statement: &mut Statement<'_>,
    params: impl Params,
    mut read: impl FnMut(Columns<'_>) -> Result<T, DatabaseError>,
) -> Result<Vec<T>, DatabaseError> {
    let mut results = Vec::new();
    for_each_row(statement, params, |columns| {
        results.push(read(columns)?);
        Ok(())
    })?;
    Ok(results)
}

pub(crate) fn query<T>(
    conn: &Connection,
    sql: &str,
    params: impl Params,
    read: impl FnMut(Columns<'_>) -> Result<T, DatabaseError>,
) -> Result<Vec<T>, DatabaseError> {
    let mut statement = conn.prepare(sql).map_err(map_sqlite_error)?;
    read_rows(&mut statement, params, read)
}

/// Runs a statement and returns how many rows it changed.
pub(crate) fn execute(
    conn: &Connection,
    sql: &str,
    params: impl Params,
) -> Result<usize, DatabaseError> {
    conn.execute(sql, params).map_err(map_sqlite_error)
}

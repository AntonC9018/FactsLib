//! Turns filters into SQL.

use facts_core::{
    DatabaseError, Filter, Fingerprint, Keep, Kind, Property, PropertyId, PropertyType,
};
use rusqlite::types::Value as SqlValue;

use crate::error::internal;

/// Returns a condition on the version `v`, and appends its parameters to `params`.
pub(crate) fn compile_filter(
    kind: &Kind,
    filter: &Filter,
    params: &mut Vec<SqlValue>,
) -> Result<String, DatabaseError> {
    match filter {
        Filter::Equals(id, fingerprint) => compile_equals(kind, *id, *fingerprint, params),
        Filter::And(left, right) => {
            let left = compile_filter(kind, left, params)?;
            let right = compile_filter(kind, right, params)?;
            Ok(format!("({left} AND {right})"))
        }
        Filter::Or(left, right) => {
            let left = compile_filter(kind, left, params)?;
            let right = compile_filter(kind, right, params)?;
            Ok(format!("({left} OR {right})"))
        }
    }
}

fn compile_equals(
    kind: &Kind,
    id: PropertyId,
    fingerprint: Option<Fingerprint>,
    params: &mut Vec<SqlValue>,
) -> Result<String, DatabaseError> {
    let property = kind
        .property(id)
        .ok_or_else(|| internal(format!("filter has unknown property id {}", id.0)))?;
    let column = format!("v.p{}", id.0);
    // The column that has the fingerprint or the value that it encodes, and the one that has the
    // value if that is another.
    let (compared, value) = match (property.property_type, property.keep) {
        (PropertyType::Text | PropertyType::Bytes, Keep::Value) => {
            (format!("{column}_fp"), Some(column))
        }
        (PropertyType::File, _) => (format!("{column}_hash"), Some(format!("{column}_path"))),
        _ => (column, None),
    };
    if let Some(fingerprint) = fingerprint {
        params.push(filter_param(property, fingerprint)?);
        return Ok(format!("{compared} = ?{}", params.len()));
    }
    // A row where only one of the two is NULL is damaged. Reading it reports that.
    Ok(match value {
        Some(value) => format!("({compared} IS NULL OR {value} IS NULL)"),
        None => format!("{compared} IS NULL"),
    })
}

fn filter_param(property: &Property, fingerprint: Fingerprint) -> Result<SqlValue, DatabaseError> {
    let bytes = fingerprint.as_bytes();
    match property.property_type {
        PropertyType::Integer | PropertyType::Timestamp => bytes
            .try_into()
            .map(|bytes| SqlValue::Integer(i64::from_le_bytes(bytes)))
            .map_err(internal),
        PropertyType::Boolean => match bytes {
            [value @ (0 | 1)] => Ok(SqlValue::Integer(i64::from(*value))),
            _ => Err(internal("filter has an invalid boolean")),
        },
        PropertyType::Text | PropertyType::Bytes | PropertyType::File => {
            Ok(SqlValue::Blob(bytes.to_vec()))
        }
    }
}

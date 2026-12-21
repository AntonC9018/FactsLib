//! Turns filters into SQL.

use facts_core::{DatabaseError, Filter, Fingerprint, Keep, Kind, PropertyId, PropertyType};
use rusqlite::types::Value as SqlValue;

use crate::encoding::compared_param;
use crate::error::internal;
use crate::schema_sql::compared_column;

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
    let compared = format!("v.{}", compared_column(id, property)?.0);
    // The column that has the value if that is another.
    let value = match (property.property_type, property.keep) {
        (PropertyType::Text | PropertyType::Bytes, Keep::Value) => Some(format!("v.p{}", id.0)),
        (PropertyType::File, _) => Some(format!("v.p{}_path", id.0)),
        _ => None,
    };
    if let Some(fingerprint) = fingerprint {
        params.push(compared_param(property, fingerprint)?);
        return Ok(format!("{compared} = ?{}", params.len()));
    }
    // A row where only one of the two is NULL is damaged. Reading it reports that.
    Ok(match value {
        Some(value) => format!("({compared} IS NULL OR {value} IS NULL)"),
        None => format!("{compared} IS NULL"),
    })
}

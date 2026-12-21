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
    if let Some(fingerprint) = fingerprint {
        params.push(compared_param(property, fingerprint)?);
        return Ok(format!("{compared} = ?{}", params.len()));
    }
    // A row where only some of the columns are NULL is damaged. Reading it reports that.
    let other_columns: &[&str] = match (property.property_type, property.keep) {
        (PropertyType::Text | PropertyType::Bytes, Keep::Value) => &[""],
        (PropertyType::File, _) => &["_path", "_size", "_mtime"],
        _ => &[],
    };
    let conditions: Vec<String> = std::iter::once(format!("{compared} IS NULL"))
        .chain(
            other_columns
                .iter()
                .map(|suffix| format!("v.p{}{suffix} IS NULL", id.0)),
        )
        .collect();
    Ok(format!("({})", conditions.join(" OR ")))
}

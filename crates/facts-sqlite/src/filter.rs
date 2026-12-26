//! Turns filters into SQL.

use facts_core::{
    DatabaseError, Filter, Fingerprint, Keep, Kind, Property, PropertyId, PropertyType,
};
use rusqlite::types::Value as SqlValue;

use crate::encoding::compared_param;
use crate::error::internal;
use crate::schema_sql::compared_column;

/// Returns a condition on the table `table`, and appends its parameters to `params`.
pub(crate) fn compile_filter(
    kind: &Kind,
    table: &str,
    filter: &Filter,
    params: &mut Vec<SqlValue>,
) -> Result<String, DatabaseError> {
    match filter {
        Filter::Equals(id, Some(value)) => compile_any_of(kind, table, *id, &[*value], params),
        Filter::Equals(id, None) => compile_null_check(kind, table, *id, true),
        Filter::Not(negated) => match &**negated {
            Filter::Equals(id, None) => compile_null_check(kind, table, *id, false),
            Filter::Not(filter) => compile_filter(kind, table, filter, params),
            Filter::Equals(_, Some(_)) | Filter::And(..) | Filter::Or(..) => {
                let negated = compile_filter(kind, table, negated, params)?;
                // SQLite has no answer for a comparison with NULL, but null differs from every value.
                Ok(format!("({negated} IS NOT TRUE)"))
            }
        },
        Filter::And(left, right) => {
            let left = compile_filter(kind, table, left, params)?;
            let right = compile_filter(kind, table, right, params)?;
            Ok(format!("({left} AND {right})"))
        }
        Filter::Or(left, right) => {
            let mut alternatives = Alternatives::default();
            alternatives.collect(left);
            alternatives.collect(right);
            alternatives.compile(kind, table, params)
        }
    }
}

/// The conditions of nested `Or`s. The values that one property is compared with are kept together,
/// because SQLite looks a row's value up in an `IN` list, but tries joined conditions one by one.
#[derive(Default)]
struct Alternatives<'a> {
    values: Vec<(PropertyId, Vec<Fingerprint>)>,
    others: Vec<&'a Filter>,
}

impl<'a> Alternatives<'a> {
    fn collect(&mut self, filter: &'a Filter) {
        match filter {
            Filter::Or(left, right) => {
                self.collect(left);
                self.collect(right);
            }
            Filter::Equals(id, Some(fingerprint)) => {
                match self.values.iter_mut().find(|(other, _)| other == id) {
                    Some((_, values)) => values.push(*fingerprint),
                    None => self.values.push((*id, vec![*fingerprint])),
                }
            }
            Filter::Equals(_, None) | Filter::Not(_) | Filter::And(..) => self.others.push(filter),
        }
    }

    fn compile(
        self,
        kind: &Kind,
        table: &str,
        params: &mut Vec<SqlValue>,
    ) -> Result<String, DatabaseError> {
        let mut conditions = Vec::new();
        for (id, values) in &self.values {
            conditions.push(compile_any_of(kind, table, *id, values, params)?);
        }
        for other in self.others {
            conditions.push(compile_filter(kind, table, other, params)?);
        }
        Ok(format!("({})", conditions.join(" OR ")))
    }
}

fn require_property(kind: &Kind, id: PropertyId) -> Result<&Property, DatabaseError> {
    kind.property(id)
        .ok_or_else(|| internal(format!("filter has unknown property id {}", id.0)))
}

fn compile_any_of(
    kind: &Kind,
    table: &str,
    id: PropertyId,
    values: &[Fingerprint],
    params: &mut Vec<SqlValue>,
) -> Result<String, DatabaseError> {
    let property = require_property(kind, id)?;
    let mut list = Vec::with_capacity(values.len());
    for &value in values {
        params.push(compared_param(property, value)?);
        list.push(format!("?{}", params.len()));
    }
    let column = compared_column(id, property)?.0;
    Ok(format!("{table}.{column} IN ({})", list.join(", ")))
}

fn compile_null_check(
    kind: &Kind,
    table: &str,
    id: PropertyId,
    is_null: bool,
) -> Result<String, DatabaseError> {
    let property = require_property(kind, id)?;
    let compared = compared_column(id, property)?.0;
    // A row where only some of the columns are NULL is damaged. It is always found, and reading it reports
    // that.
    let other_columns: &[&str] = match (property.property_type, property.keep) {
        (PropertyType::Text | PropertyType::Bytes, Keep::Value) => &[""],
        // A file may have no folder, but a missing one has none.
        (PropertyType::File, _) if is_null => &["_path", "_size", "_mtime"],
        (PropertyType::File, _) => &["_folder", "_path", "_size", "_mtime"],
        _ => &[],
    };
    let check = if is_null { "IS NULL" } else { "IS NOT NULL" };
    let conditions: Vec<String> = std::iter::once(format!("{table}.{compared} {check}"))
        .chain(
            other_columns
                .iter()
                .map(|suffix| format!("{table}.p{}{suffix} {check}", id.0)),
        )
        .collect();
    Ok(format!("({})", conditions.join(" OR ")))
}

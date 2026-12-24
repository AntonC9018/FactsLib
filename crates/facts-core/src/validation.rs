//! Checks of what the host passes in.

use std::ops::Range;
use std::sync::Arc;

use crate::batch::{BatchRow, FactBatch, RowKind, ValueError};
use crate::database::Filter;
use crate::schema::{
    Keep, Kind, KindId, Property, PropertyId, PropertyRole, PropertyType, Schema, is_same_schema,
    properties_with_ids,
};
use crate::value::{Fingerprint, Value};

pub(crate) fn unknown_kind(kind: KindId) -> ValueError {
    ValueError::new(format!("unknown kind id: {}", kind.0))
}

/// Returns every row of `batch` in order.
pub(crate) fn rows_of(batch: &FactBatch) -> impl Iterator<Item = BatchRow<'_>> {
    rows_in(batch, 0..batch.len())
}

/// Returns the rows of `batch` with the positions `rows`.
pub(crate) fn rows_in(batch: &FactBatch, rows: Range<usize>) -> impl Iterator<Item = BatchRow<'_>> {
    rows.map(move |row| BatchRow { batch, row })
}

/// Returns the fact kind of `row`, which must not be a partition key.
pub(crate) fn fact_kind_of(row: BatchRow<'_>) -> Result<(KindId, &Kind), ValueError> {
    match row.batch.row_kind(row.row) {
        Some(RowKind::Kind(id)) => {
            let kind = row
                .batch
                .schema()
                .kind(id)
                .ok_or_else(|| unknown_kind(id))?;
            Ok((id, kind))
        }
        Some(RowKind::PartitionKey) => Err(ValueError::new(format!(
            "row {} is a partition key, expected a fact kind",
            row.row
        ))),
        None => Err(ValueError::new(format!("there is no row {}", row.row))),
    }
}

pub(crate) fn value_of(row: BatchRow<'_>, property: PropertyId) -> Result<Value<'_>, ValueError> {
    row.batch
        .get(row.row, property)
        .ok_or_else(|| ValueError::new(format!("row {} has no property {}", row.row, property.0)))
}

pub(crate) fn validate_fact_rows(
    facts: &FactBatch,
    expected_kind: Option<KindId>,
) -> Result<(), ValueError> {
    for row in rows_of(facts) {
        let (kind_id, kind) = fact_kind_of(row)?;
        if let Some(expected) = expected_kind
            && kind_id != expected
        {
            return Err(ValueError::new(format!(
                "row {} has kind {}, expected kind {}",
                row.row, kind_id.0, expected.0
            )));
        }
        for (id, property) in properties_with_ids(&kind.properties) {
            validate_fact_value(facts.schema(), kind, row, property, value_of(row, id)?)?;
        }
    }
    Ok(())
}

fn validate_fact_value(
    schema: &Schema,
    kind: &Kind,
    row: BatchRow<'_>,
    property: &Property,
    value: Value<'_>,
) -> Result<(), ValueError> {
    match value {
        Value::Missing if property.role != PropertyRole::Optional => Err(ValueError::new(format!(
            "row {} of kind '{}' is missing {:?} property '{}'",
            row.row, kind.name, property.role, property.name
        ))),
        Value::File {
            folder: Some(folder),
            ..
        } if !schema.has_input_folder(folder) => Err(ValueError::new(format!(
            "undeclared input folder '{folder}'"
        ))),
        Value::Missing
        | Value::Integer(_)
        | Value::Timestamp(_)
        | Value::Boolean(_)
        | Value::Text(_)
        | Value::Bytes(_)
        | Value::Hash(_)
        | Value::Fingerprint(_)
        | Value::File { .. } => Ok(()),
    }
}

pub(crate) fn validate_key_rows(keys: &FactBatch) -> Result<(), ValueError> {
    for row in rows_of(keys) {
        let (_, kind) = fact_kind_of(row)?;
        for (id, property) in properties_with_ids(&kind.properties) {
            let is_missing = value_of(row, id)? == Value::Missing;
            let is_key = property.role == PropertyRole::Key;
            if is_key && is_missing {
                return Err(ValueError::new(format!(
                    "row {} of kind '{}' is missing key property '{}'",
                    row.row, kind.name, property.name
                )));
            }
            if !is_key && !is_missing {
                return Err(ValueError::new(format!(
                    "row {} of kind '{}' must not set non-key property '{}' when retracting",
                    row.row, kind.name, property.name
                )));
            }
        }
    }
    Ok(())
}

/// Checks that `key` is a partition key of `schema`, and returns the fingerprints of its values.
pub(crate) fn partition_key_of(
    schema: &Arc<Schema>,
    key: &FactBatch,
) -> Result<Vec<Fingerprint>, ValueError> {
    if key.len() != 1 {
        return Err(ValueError::new(
            "partition key batch must contain exactly one row",
        ));
    }
    if key.row_kind(0) != Some(RowKind::PartitionKey) {
        return Err(ValueError::new(
            "partition key row must have RowKind::PartitionKey",
        ));
    }
    if !is_same_schema(key.schema(), schema) {
        return Err(ValueError::new(
            "partition key schema does not match engine schema",
        ));
    }
    let row = BatchRow { batch: key, row: 0 };
    properties_with_ids(schema.partition_properties())
        .map(|(id, property)| {
            Fingerprint::of(value_of(row, id)?).ok_or_else(|| {
                ValueError::new(format!(
                    "partition key is missing property '{}'",
                    property.name
                ))
            })
        })
        .collect()
}

pub(crate) fn validate_filter(kind: &Kind, filter: &Filter) -> Result<(), ValueError> {
    match filter {
        Filter::Equals(id, value) => {
            let property = kind.property(*id).ok_or_else(|| {
                ValueError::new(format!(
                    "unknown property id {} on kind '{}'",
                    id.0, kind.name
                ))
            })?;
            match value {
                None if property.role != PropertyRole::Optional => Err(ValueError::new(format!(
                    "filter cannot match missing on non-optional property '{}'",
                    property.name
                ))),
                Some(value) if !can_equal(property, *value) => Err(ValueError::new(format!(
                    "filter value of {} bytes can never equal property '{}' ({:?}, {:?})",
                    value.as_bytes().len(),
                    property.name,
                    property.property_type,
                    property.keep
                ))),
                None | Some(_) => Ok(()),
            }
        }
        Filter::And(left, right) | Filter::Or(left, right) => {
            validate_filter(kind, left)?;
            validate_filter(kind, right)
        }
    }
}

/// Checks a filter that can only name properties of the key.
pub(crate) fn validate_key_filter(kind: &Kind, filter: &Filter) -> Result<(), ValueError> {
    validate_filter(kind, filter)?;
    match filter {
        Filter::Equals(id, _) => {
            if let Some(property) = kind.property(*id)
                && property.role != PropertyRole::Key
            {
                return Err(ValueError::new(format!(
                    "the filter can only use the key of kind '{}', which '{}' is not in",
                    kind.name, property.name
                )));
            }
            Ok(())
        }
        Filter::And(left, right) | Filter::Or(left, right) => {
            validate_key_filter(kind, left)?;
            validate_key_filter(kind, right)
        }
    }
}

/// Whether some value of `property` can have this fingerprint.
fn can_equal(property: &Property, fingerprint: Fingerprint) -> bool {
    let bytes = fingerprint.as_bytes();
    match (property.property_type, property.keep) {
        (PropertyType::Integer | PropertyType::Timestamp, _) => bytes.len() == size_of::<i64>(),
        (PropertyType::Boolean, _) => matches!(bytes, [0 | 1]),
        (PropertyType::File, _) | (PropertyType::Text | PropertyType::Bytes, Keep::Hash) => {
            bytes.len() == size_of::<crate::value::Hash>()
        }
        (PropertyType::Text | PropertyType::Bytes, Keep::Value | Keep::Fingerprint) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepts(property_type: PropertyType, keep: Keep, bytes: &[u8]) -> Option<bool> {
        let kind = Kind {
            name: "kind".to_owned(),
            properties: vec![Property {
                name: "property".to_owned(),
                property_type,
                keep,
                role: PropertyRole::Optional,
            }],
        };
        let filter = Filter::Equals(PropertyId(0), Some(Fingerprint::from_bytes(bytes)?));
        Some(validate_filter(&kind, &filter).is_ok())
    }

    #[test]
    fn filters_that_can_never_match_are_refused() {
        for property_type in [PropertyType::Integer, PropertyType::Timestamp] {
            assert_eq!(accepts(property_type, Keep::Value, &[0; 8]), Some(true));
            assert_eq!(accepts(property_type, Keep::Value, &[0; 7]), Some(false));
        }
        for (bytes, expected) in [
            (&[0][..], true),
            (&[1], true),
            (&[2], false),
            (&[], false),
            (&[1, 0], false),
        ] {
            assert_eq!(
                accepts(PropertyType::Boolean, Keep::Value, bytes),
                Some(expected)
            );
        }
        for (property_type, keep) in [
            (PropertyType::File, Keep::Value),
            (PropertyType::Text, Keep::Hash),
        ] {
            assert_eq!(accepts(property_type, keep, &[0; 32]), Some(true));
            assert_eq!(accepts(property_type, keep, b"short"), Some(false));
        }
        assert_eq!(
            accepts(PropertyType::Text, Keep::Value, b"short"),
            Some(true)
        );
    }
}

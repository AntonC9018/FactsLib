//! Validated change sets and resulting change counts.

use crate::batch::{FactBatch, RowKind, ValueError};
use crate::schema::{KindId, Property, PropertyId, PropertyRole, Schema};
use crate::value::Value;

#[derive(Debug)]
pub(crate) enum ChangeOp {
    Record {
        facts: FactBatch,
        note: String,
    },
    Retract {
        keys: FactBatch,
        note: String,
    },
    Rescan {
        kind: KindId,
        facts: FactBatch,
        note: String,
    },
}

/// Copies what it is given. Facts and keys of a kind are kept in separate tables.
#[derive(Debug)]
pub struct ChangeSet {
    schema: Schema,
    ops: Vec<ChangeOp>,
}

impl ChangeSet {
    /// Creates an empty change set validated against `schema`.
    #[must_use]
    pub fn new(schema: &Schema) -> Self {
        Self {
            schema: schema.clone(),
            ops: Vec::new(),
        }
    }

    /// Adds a batch of facts to record with the given note.
    pub fn record(&mut self, facts: &FactBatch, note: &str) -> Result<(), ValueError> {
        if !facts.matches_schema(&self.schema) {
            return Err(ValueError::new(
                "fact batch schema does not match change set schema",
            ));
        }
        validate_fact_rows(&self.schema, facts, None)?;
        self.ops.push(ChangeOp::Record {
            facts: facts.clone_internal(),
            note: note.to_owned(),
        });
        Ok(())
    }

    /// Adds a batch of keys to retract with the given note.
    pub fn retract(&mut self, keys: &FactBatch, note: &str) -> Result<(), ValueError> {
        if !keys.matches_schema(&self.schema) {
            return Err(ValueError::new(
                "key batch schema does not match change set schema",
            ));
        }
        validate_key_rows(&self.schema, keys)?;
        self.ops.push(ChangeOp::Retract {
            keys: keys.clone_internal(),
            note: note.to_owned(),
        });
        Ok(())
    }

    /// Replaces the full set of present facts for `kind`, retracting any omitted facts.
    pub fn rescan(
        &mut self,
        kind: KindId,
        facts: &FactBatch,
        note: &str,
    ) -> Result<(), ValueError> {
        let kind_schema = self
            .schema
            .kind(kind)
            .ok_or_else(|| ValueError::new(format!("unknown kind id: {}", kind.0)))?;
        if !facts.kind_matches_properties(kind, &kind_schema.properties) {
            return Err(ValueError::new(
                "fact batch schema does not match change set schema",
            ));
        }
        validate_fact_rows(&self.schema, facts, Some(kind))?;
        self.ops.push(ChangeOp::Rescan {
            kind,
            facts: facts.clone_internal(),
            note: note.to_owned(),
        });
        Ok(())
    }

    pub(crate) fn schema(&self) -> &Schema {
        &self.schema
    }

    pub(crate) fn ops(&self) -> &[ChangeOp] {
        &self.ops
    }
}

/// Summary counts returned by saving a [`ChangeSet`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChangeCounts {
    pub added: u32,
    pub changed: u32,
    pub retracted: u32,
    pub unchanged: u32,
}

fn validate_fact_rows(
    schema: &Schema,
    facts: &FactBatch,
    expected_kind: Option<KindId>,
) -> Result<(), ValueError> {
    for row in 0..facts.len() {
        let kind = match facts.row_kind(row) {
            Some(RowKind::Kind(kind)) => kind,
            Some(RowKind::PartitionKey) => {
                return Err(ValueError::new(format!(
                    "row {row} is a partition key, expected a fact kind"
                )));
            }
            None => {
                return Err(ValueError::new(format!("row {row} has an invalid kind")));
            }
        };
        if let Some(expected) = expected_kind
            && kind != expected
        {
            return Err(ValueError::new(format!(
                "row {row} has kind {}, expected kind {}",
                kind.0, expected.0
            )));
        }
        let kind_schema = schema
            .kind(kind)
            .ok_or_else(|| ValueError::new(format!("unknown kind id: {}", kind.0)))?;
        if !facts.kind_matches_properties(kind, &kind_schema.properties) {
            return Err(ValueError::new(format!(
                "fact batch layout for kind '{}' does not match schema",
                kind_schema.name
            )));
        }
        validate_fact_row(
            schema,
            &kind_schema.properties,
            &kind_schema.name,
            facts,
            row,
        )?;
    }
    Ok(())
}

fn validate_fact_row(
    schema: &Schema,
    properties: &[Property],
    kind_name: &str,
    facts: &FactBatch,
    row: usize,
) -> Result<(), ValueError> {
    for (index, property) in properties.iter().enumerate() {
        let prop_id = property_id_from_index(index)?;
        let value = facts
            .get(row, prop_id)
            .ok_or_else(|| ValueError::new(format!("missing property slot {}", property.name)))?;
        match value {
            Value::Missing => {
                if matches!(property.role, PropertyRole::Key | PropertyRole::Required) {
                    return Err(ValueError::new(format!(
                        "row {row} of kind '{kind_name}' is missing {:?} property '{}'",
                        property.role, property.name
                    )));
                }
            }
            Value::File {
                folder: Some(folder_name),
                ..
            } => {
                if !schema.has_input_folder(folder_name) {
                    return Err(ValueError::new(format!(
                        "undeclared input folder '{folder_name}'"
                    )));
                }
            }
            Value::Integer(_)
            | Value::Timestamp(_)
            | Value::Boolean(_)
            | Value::Text(_)
            | Value::Bytes(_)
            | Value::Hash(_)
            | Value::Fingerprint(_)
            | Value::File { folder: None, .. } => {}
        }
    }
    Ok(())
}

fn validate_key_rows(schema: &Schema, keys: &FactBatch) -> Result<(), ValueError> {
    for row in 0..keys.len() {
        let kind = match keys.row_kind(row) {
            Some(RowKind::Kind(kind)) => kind,
            Some(RowKind::PartitionKey) => {
                return Err(ValueError::new(format!(
                    "row {row} is a partition key, expected a fact kind"
                )));
            }
            None => {
                return Err(ValueError::new(format!("row {row} has an invalid kind")));
            }
        };
        let kind_schema = schema
            .kind(kind)
            .ok_or_else(|| ValueError::new(format!("unknown kind id: {}", kind.0)))?;
        if !keys.kind_matches_properties(kind, &kind_schema.properties) {
            return Err(ValueError::new(format!(
                "key batch layout for kind '{}' does not match schema",
                kind_schema.name
            )));
        }
        for (index, property) in kind_schema.properties.iter().enumerate() {
            let prop_id = property_id_from_index(index)?;
            let value = keys.get(row, prop_id).ok_or_else(|| {
                ValueError::new(format!("missing property slot {}", property.name))
            })?;
            match (property.role, value) {
                (PropertyRole::Key, Value::Missing) => {
                    return Err(ValueError::new(format!(
                        "row {row} of kind '{}' is missing key property '{}'",
                        kind_schema.name, property.name
                    )));
                }
                (PropertyRole::Required | PropertyRole::Optional, Value::Missing)
                | (PropertyRole::Key, _) => {}
                (PropertyRole::Required | PropertyRole::Optional, _) => {
                    return Err(ValueError::new(format!(
                        "row {row} of kind '{}' must not set non-key property '{}' when retracting",
                        kind_schema.name, property.name
                    )));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn property_id_from_index(index: usize) -> Result<PropertyId, ValueError> {
    u32::try_from(index)
        .map(PropertyId)
        .map_err(|err| ValueError::new(format!("property index exceeds u32: {err}")))
}

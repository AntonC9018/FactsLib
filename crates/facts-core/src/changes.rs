//! Validated change sets and resulting change counts.

use crate::batch::{FactBatch, ValueError};
use crate::schema::{KindId, Schema};
use crate::validation::{unknown_kind, validate_fact_rows, validate_key_rows};

/// What to do with the rows of an [`Operation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Record,
    /// The rows hold only keys.
    Retract,
    /// The rows are all present facts of the kind.
    Rescan(KindId),
}

#[derive(Debug)]
pub(crate) struct Operation {
    pub(crate) action: Action,
    pub(crate) rows: FactBatch,
    pub(crate) note: String,
}

/// Operations that are saved together, applied in the order they were added. Copies the batches it
/// is given.
#[derive(Debug)]
pub struct ChangeSet {
    schema: Schema,
    operations: Vec<Operation>,
}

impl ChangeSet {
    /// Creates an empty change set validated against `schema`.
    #[must_use]
    pub fn new(schema: &Schema) -> Self {
        Self {
            schema: schema.clone(),
            operations: Vec::new(),
        }
    }

    /// Adds a batch of facts to record with the given note.
    pub fn record(&mut self, facts: &FactBatch, note: &str) -> Result<(), ValueError> {
        self.require_same_schema(facts)?;
        validate_fact_rows(&self.schema, facts, None)?;
        self.push(Action::Record, facts, note);
        Ok(())
    }

    /// Adds a batch of keys to retract with the given note.
    pub fn retract(&mut self, keys: &FactBatch, note: &str) -> Result<(), ValueError> {
        self.require_same_schema(keys)?;
        validate_key_rows(&self.schema, keys)?;
        self.push(Action::Retract, keys, note);
        Ok(())
    }

    /// Replaces the full set of present facts for `kind`, retracting any omitted facts.
    pub fn rescan(
        &mut self,
        kind: KindId,
        facts: &FactBatch,
        note: &str,
    ) -> Result<(), ValueError> {
        let kind_schema = self.schema.kind(kind).ok_or_else(|| unknown_kind(kind))?;
        if !facts.kind_matches_properties(kind, &kind_schema.properties) {
            return Err(schema_mismatch());
        }
        validate_fact_rows(&self.schema, facts, Some(kind))?;
        self.push(Action::Rescan(kind), facts, note);
        Ok(())
    }

    pub(crate) fn schema(&self) -> &Schema {
        &self.schema
    }

    pub(crate) fn operations(&self) -> &[Operation] {
        &self.operations
    }

    fn require_same_schema(&self, batch: &FactBatch) -> Result<(), ValueError> {
        if batch.matches_schema(&self.schema) {
            Ok(())
        } else {
            Err(schema_mismatch())
        }
    }

    fn push(&mut self, action: Action, rows: &FactBatch, note: &str) {
        self.operations.push(Operation {
            action,
            rows: rows.clone_internal(),
            note: note.to_owned(),
        });
    }
}

fn schema_mismatch() -> ValueError {
    ValueError::new("batch schema does not match change set schema")
}

/// Summary counts returned by saving a [`ChangeSet`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChangeCounts {
    pub added: u32,
    pub changed: u32,
    pub retracted: u32,
    pub unchanged: u32,
}

impl ChangeCounts {
    pub(crate) fn checked_add(self, other: Self) -> Option<Self> {
        Some(Self {
            added: self.added.checked_add(other.added)?,
            changed: self.changed.checked_add(other.changed)?,
            retracted: self.retracted.checked_add(other.retracted)?,
            unchanged: self.unchanged.checked_add(other.unchanged)?,
        })
    }
}

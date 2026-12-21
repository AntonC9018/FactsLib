//! Validated change sets and resulting change counts.

use std::ops::Range;
use std::sync::Arc;

use crate::batch::{FactBatch, RowKind, ValueError};
use crate::schema::{KindId, Schema, is_same_schema, properties_with_ids};
use crate::validation::{
    fact_kind_of, rows_of, unknown_kind, validate_fact_rows, validate_key_rows,
};

/// What to do with the rows of an [`Operation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Record,
    /// The rows hold only keys.
    Retract,
    /// The rows are all present facts of the kind.
    Rescan(KindId),
}

#[derive(Debug, Clone)]
pub(crate) struct Operation {
    pub(crate) action: Action,
    /// Which rows of the change set belong to this operation.
    pub(crate) rows: Range<usize>,
    pub(crate) note: String,
}

/// Operations that are saved together, applied in the order they were added. Copies the rows it is
/// given.
#[derive(Debug)]
pub struct ChangeSet {
    /// The rows of all operations.
    pub(crate) rows: FactBatch,
    pub(crate) operations: Vec<Operation>,
}

impl ChangeSet {
    /// Creates an empty change set validated against `schema`.
    #[must_use]
    pub fn new(schema: &Arc<Schema>) -> Self {
        Self {
            rows: FactBatch::new(schema),
            operations: Vec::new(),
        }
    }

    /// Adds a batch of facts to record with the given note.
    pub fn record(&mut self, facts: &FactBatch, note: &str) -> Result<(), ValueError> {
        self.require_same_schema(facts)?;
        validate_fact_rows(facts, None)?;
        self.push(Action::Record, facts, note)
    }

    /// Adds a batch of keys to retract with the given note.
    pub fn retract(&mut self, keys: &FactBatch, note: &str) -> Result<(), ValueError> {
        self.require_same_schema(keys)?;
        validate_key_rows(keys)?;
        self.push(Action::Retract, keys, note)
    }

    /// Replaces the full set of present facts for `kind`, retracting any omitted facts.
    pub fn rescan(
        &mut self,
        kind: KindId,
        facts: &FactBatch,
        note: &str,
    ) -> Result<(), ValueError> {
        self.require_same_schema(facts)?;
        if self.schema().kind(kind).is_none() {
            return Err(unknown_kind(kind));
        }
        validate_fact_rows(facts, Some(kind))?;
        self.push(Action::Rescan(kind), facts, note)
    }

    pub(crate) fn schema(&self) -> &Arc<Schema> {
        self.rows.schema()
    }

    fn require_same_schema(&self, batch: &FactBatch) -> Result<(), ValueError> {
        if is_same_schema(batch.schema(), self.schema()) {
            Ok(())
        } else {
            Err(ValueError::new(
                "batch schema does not match change set schema",
            ))
        }
    }

    fn push(&mut self, action: Action, rows: &FactBatch, note: &str) -> Result<(), ValueError> {
        let start = self.rows.len();
        for row in rows_of(rows) {
            let (kind_id, kind) = fact_kind_of(row)?;
            let same_ids = properties_with_ids(&kind.properties).map(|(id, _)| (id, id));
            self.rows.add_copy(RowKind::Kind(kind_id), row, same_ids)?;
        }
        self.operations.push(Operation {
            action,
            rows: start..self.rows.len(),
            note: note.to_owned(),
        });
        Ok(())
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

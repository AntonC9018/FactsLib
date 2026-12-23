//! Validated change sets and resulting change counts.

use std::ops::Range;
use std::sync::Arc;

use crate::batch::{FactBatch, ValueError};
use crate::schema::{Kind, KindId, Schema, is_same_schema};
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
        self.require_recorded_by_host(facts)?;
        self.push(Action::Record, facts, note)
    }

    /// Adds a batch of keys to retract with the given note.
    pub fn retract(&mut self, keys: &FactBatch, note: &str) -> Result<(), ValueError> {
        self.require_same_schema(keys)?;
        validate_key_rows(keys)?;
        self.require_recorded_by_host(keys)?;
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
        let kind_schema = self.schema().kind(kind).ok_or_else(|| unknown_kind(kind))?;
        refuse_derived(self.schema(), kind, kind_schema)?;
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

    fn require_recorded_by_host(&self, batch: &FactBatch) -> Result<(), ValueError> {
        rows_of(batch).try_for_each(|row| {
            let (kind_id, kind) = fact_kind_of(row)?;
            refuse_derived(self.schema(), kind_id, kind)
        })
    }

    fn push(&mut self, action: Action, rows: &FactBatch, note: &str) -> Result<(), ValueError> {
        let start = self.rows.len();
        for row in rows_of(rows) {
            self.rows.add_copy(row)?;
        }
        self.operations.push(Operation {
            action,
            rows: start..self.rows.len(),
            note: note.to_owned(),
        });
        Ok(())
    }
}

/// A fact kind holds only facts from the host, or only facts that rules output.
fn refuse_derived(schema: &Schema, kind_id: KindId, kind: &Kind) -> Result<(), ValueError> {
    match schema.maker_of(kind_id) {
        Some(rule) => Err(ValueError::new(format!(
            "kind '{}' cannot be changed by the host, because rule '{}' outputs it",
            kind.name, rule.name
        ))),
        None => Ok(()),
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

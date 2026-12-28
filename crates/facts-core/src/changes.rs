//! Validated change sets and resulting change counts.

use std::ops::Range;
use std::sync::Arc;

use crate::batch::{FactBatch, ValueError};
use crate::files::{WrittenFiles, check_written_files};
use crate::rules::RuleId;
use crate::schema::{Kind, KindId, Schema, is_same_schema, properties_with_ids};
use crate::validation::{
    fact_kind_of, rows_of, unknown_kind, validate_fact_rows, validate_key_rows, value_of,
};
use crate::value::{FileOrigin, Value};

/// What to do with the rows of an [`Operation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Record,
    /// The rows hold only keys. Those of derived facts become manual entries without content.
    Retract,
    AddManualEntries,
    /// The rows hold only keys.
    WithdrawManualEntries,
    /// The rows hold only the keys of the anchor facts. There are none if the rule has no anchor.
    RequestRerun(RuleId),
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
/// given. Dropping it deletes the files it wrote that no saved entry has.
#[derive(Debug)]
pub struct ChangeSet {
    /// The rows of all operations.
    pub(crate) rows: FactBatch,
    pub(crate) operations: Vec<Operation>,
    /// The files that it wrote, once it has created one.
    pub(crate) files: Option<Arc<WrittenFiles>>,
}

impl ChangeSet {
    /// Creates an empty change set validated against `schema`.
    #[must_use]
    pub fn new(schema: &Arc<Schema>) -> Self {
        Self {
            rows: FactBatch::new(schema),
            operations: Vec::new(),
            files: None,
        }
    }

    /// Adds a batch of facts to record with the given note.
    pub fn record(&mut self, facts: &FactBatch, note: &str) -> Result<(), ValueError> {
        self.require_same_schema(facts)?;
        validate_fact_rows(facts, None)?;
        self.require_recorded_by_host(facts)?;
        refuse_written_files(facts)?;
        self.push(Action::Record, facts, note)
    }

    /// Adds a batch of keys to retract with the given note. The retraction of a derived fact is a
    /// manual entry: the fact does not apply until the entry is withdrawn.
    pub fn retract(&mut self, keys: &FactBatch, note: &str) -> Result<(), ValueError> {
        self.require_same_schema(keys)?;
        validate_key_rows(keys)?;
        self.push(Action::Retract, keys, note)
    }

    /// Adds derived facts that the user entered. Each counts instead of what jobs output, until it is
    /// withdrawn.
    pub fn add_manual_entries(&mut self, facts: &FactBatch, note: &str) -> Result<(), ValueError> {
        self.require_same_schema(facts)?;
        validate_fact_rows(facts, None)?;
        self.require_derived(facts)?;
        check_written_files(facts, self.files.as_deref())?;
        self.push(Action::AddManualEntries, facts, note)
    }

    /// Withdraws the manual entries with these keys. Those that do not exist are left out.
    pub fn withdraw_manual_entries(&mut self, keys: &FactBatch) -> Result<(), ValueError> {
        self.require_same_schema(keys)?;
        validate_key_rows(keys)?;
        self.require_derived(keys)?;
        self.push(Action::WithdrawManualEntries, keys, "")
    }

    /// Requests that jobs of `rule` run again. `keys` has the keys of their anchor facts, or is `None`
    /// if the rule has no anchor.
    pub fn request_rerun(
        &mut self,
        rule: RuleId,
        keys: Option<&FactBatch>,
        note: &str,
    ) -> Result<(), ValueError> {
        let declared = self
            .schema()
            .rule(rule)
            .ok_or_else(|| ValueError::new(format!("unknown rule id: {}", rule.0)))?;
        match (declared.anchor(), keys) {
            (Some((_, anchor)), Some(keys)) => {
                self.require_same_schema(keys)?;
                validate_key_rows(keys)?;
                for row in rows_of(keys) {
                    let (kind_id, kind) = fact_kind_of(row)?;
                    if kind_id != anchor.kind {
                        return Err(ValueError::new(format!(
                            "rule '{}' has no jobs for facts of kind '{}'",
                            declared.name, kind.name
                        )));
                    }
                }
                self.push(Action::RequestRerun(rule), keys, note)
            }
            (None, None) => {
                let empty = FactBatch::new(self.schema());
                self.push(Action::RequestRerun(rule), &empty, note)
            }
            (Some(_), None) => Err(ValueError::new(format!(
                "rule '{}' has an anchor, so the key of its fact must say which job runs again",
                declared.name
            ))),
            (None, Some(_)) => Err(ValueError::new(format!(
                "rule '{}' has no anchor, so its only job has no key",
                declared.name
            ))),
        }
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
        refuse_written_files(facts)?;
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

    fn require_derived(&self, batch: &FactBatch) -> Result<(), ValueError> {
        rows_of(batch).try_for_each(|row| {
            let (kind_id, kind) = fact_kind_of(row)?;
            if self.schema().maker_of(kind_id).is_some() {
                return Ok(());
            }
            Err(ValueError::new(format!(
                "kind '{}' has no manual entries, because no rule outputs it: record a new version",
                kind.name
            )))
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
            "facts of kind '{}' cannot be recorded, because rule '{}' outputs them: \
             add a manual entry",
            kind.name, rule.name
        ))),
        None => Ok(()),
    }
}

/// What the host records comes from outside, so it cannot have files that jobs or change sets wrote.
fn refuse_written_files(facts: &FactBatch) -> Result<(), ValueError> {
    for row in rows_of(facts) {
        let (_, kind) = fact_kind_of(row)?;
        for (id, property) in properties_with_ids(&kind.properties) {
            if let Value::File {
                origin: FileOrigin::Written { .. },
                path,
                ..
            } = value_of(row, id)?
            {
                return Err(ValueError::new(format!(
                    "property '{}' of kind '{}' has the file '{path}', which is not from an input \
                     folder",
                    property.name, kind.name
                )));
            }
        }
    }
    Ok(())
}

/// Summary counts returned by saving a [`ChangeSet`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChangeCounts {
    pub added: u32,
    pub changed: u32,
    pub retracted: u32,
    /// Changes of any sort that did nothing.
    pub unchanged: u32,
    /// Manual entries that are new or replace another one, also those without content.
    pub manual_entries: u32,
    pub withdrawn_entries: u32,
    pub rerun_requests: u32,
}

impl ChangeCounts {
    pub(crate) fn checked_add(self, other: Self) -> Option<Self> {
        Some(Self {
            added: self.added.checked_add(other.added)?,
            changed: self.changed.checked_add(other.changed)?,
            retracted: self.retracted.checked_add(other.retracted)?,
            unchanged: self.unchanged.checked_add(other.unchanged)?,
            manual_entries: self.manual_entries.checked_add(other.manual_entries)?,
            withdrawn_entries: self
                .withdrawn_entries
                .checked_add(other.withdrawn_entries)?,
            rerun_requests: self.rerun_requests.checked_add(other.rerun_requests)?,
        })
    }
}

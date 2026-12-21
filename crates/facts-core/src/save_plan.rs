//! Decides what a save writes. Pure: the caller reads the stored facts and writes the versions.

use std::collections::HashMap;

use crate::batch::BatchRow;
use crate::changes::{Action, ChangeCounts, Operation};
use crate::database::{StoredContent, StoredFact, StoredValue, VersionContent};
use crate::error::EngineError;
use crate::schema::{FactId, Kind, KindId, Schema, properties_with_ids};
use crate::validation::{fact_kind_of, rows_of, value_of};
use crate::value::{Fingerprint, Value};

/// What one fact must be after the save.
#[derive(Debug)]
struct DesiredFact<'a> {
    key: Vec<Fingerprint>,
    /// Holds only the key if `retracted`.
    row: BatchRow<'a>,
    retracted: bool,
    note: &'a str,
}

/// What the facts of one kind must be after the save.
#[derive(Debug, Default)]
pub(crate) struct DesiredFacts<'a> {
    /// The note of the last rescan, which retracts every fact that is not in `facts`.
    rescan_note: Option<&'a str>,
    facts: Vec<DesiredFact<'a>>,
    index_by_key: HashMap<Vec<Fingerprint>, usize>,
}

impl<'a> DesiredFacts<'a> {
    pub(crate) fn is_empty(&self) -> bool {
        self.rescan_note.is_none() && self.facts.is_empty()
    }

    pub(crate) fn is_rescan(&self) -> bool {
        self.rescan_note.is_some()
    }

    /// The rows whose keys identify the facts, in the order that [`plan_by_key`] expects.
    pub(crate) fn rows(&self) -> Vec<BatchRow<'a>> {
        self.facts.iter().map(|fact| fact.row).collect()
    }

    fn set(&mut self, fact: DesiredFact<'a>) {
        let existing = self.index_by_key.get(&fact.key);
        if let Some(slot) = existing.and_then(|&index| self.facts.get_mut(index)) {
            *slot = fact;
        } else {
            self.index_by_key.insert(fact.key.clone(), self.facts.len());
            self.facts.push(fact);
        }
    }
}

/// Reduces `operations` to the last state they give each fact. The result has one entry per kind
/// of `schema`, in its order.
pub(crate) fn collect_desired<'a>(
    schema: &Schema,
    operations: &'a [Operation],
) -> Result<Vec<DesiredFacts<'a>>, EngineError> {
    let mut kinds: Vec<DesiredFacts<'a>> = schema
        .kinds()
        .iter()
        .map(|_| DesiredFacts::default())
        .collect();
    for operation in operations {
        if let Action::Rescan(kind) = operation.action {
            *desired_of_kind(&mut kinds, kind)? = DesiredFacts {
                rescan_note: Some(&operation.note),
                ..DesiredFacts::default()
            };
        }
        for row in rows_of(&operation.rows) {
            let (kind_id, kind) = fact_kind_of(schema, row).map_err(EngineError::internal)?;
            desired_of_kind(&mut kinds, kind_id)?.set(DesiredFact {
                key: key_of(kind, row)?,
                row,
                retracted: operation.action == Action::Retract,
                note: &operation.note,
            });
        }
    }
    Ok(kinds)
}

fn desired_of_kind<'a, 'b>(
    kinds: &'b mut [DesiredFacts<'a>],
    kind: KindId,
) -> Result<&'b mut DesiredFacts<'a>, EngineError> {
    kinds
        .get_mut(kind.index())
        .ok_or_else(|| EngineError::internal("operation has an unknown kind"))
}

fn key_of(kind: &Kind, row: BatchRow<'_>) -> Result<Vec<Fingerprint>, EngineError> {
    kind.key_properties()
        .map(|(id, property)| {
            let value = value_of(row, id).map_err(EngineError::internal)?;
            Fingerprint::of(value).ok_or_else(|| {
                EngineError::internal(format!("key property '{}' is missing", property.name))
            })
        })
        .collect()
}

/// A version to write. A new fact has no id yet.
#[derive(Debug)]
pub(crate) struct PlannedWrite<'a> {
    pub(crate) fact: Option<FactId>,
    pub(crate) content: VersionContent<'a>,
    pub(crate) note: &'a str,
}

/// What a save does to the facts of one kind.
#[derive(Debug, Default)]
pub(crate) struct KindPlan<'a> {
    pub(crate) writes: Vec<PlannedWrite<'a>>,
    pub(crate) counts: ChangeCounts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Added,
    Changed,
    Retracted,
    Unchanged,
}

impl<'a> KindPlan<'a> {
    fn add(
        &mut self,
        kind: &Kind,
        stored: Option<&StoredFact>,
        desired: &DesiredFact<'a>,
    ) -> Result<(), EngineError> {
        let outcome = decide(kind, stored, desired)?;
        self.count(outcome)?;
        if outcome != Outcome::Unchanged {
            self.writes.push(PlannedWrite {
                fact: stored.map(|stored| stored.fact),
                content: if desired.retracted {
                    VersionContent::Retraction
                } else {
                    VersionContent::Values(desired.row)
                },
                note: desired.note,
            });
        }
        Ok(())
    }

    fn count(&mut self, outcome: Outcome) -> Result<(), EngineError> {
        let count = match outcome {
            Outcome::Added => &mut self.counts.added,
            Outcome::Changed => &mut self.counts.changed,
            Outcome::Retracted => &mut self.counts.retracted,
            Outcome::Unchanged => &mut self.counts.unchanged,
        };
        *count = count
            .checked_add(1)
            .ok_or_else(|| EngineError::internal("change count overflow"))?;
        Ok(())
    }
}

/// Plans changes of single facts. `stored` has the stored fact, if any, of each row of `desired`.
pub(crate) fn plan_by_key<'a>(
    kind: &Kind,
    stored: &[Option<StoredFact>],
    desired: &DesiredFacts<'a>,
) -> Result<KindPlan<'a>, EngineError> {
    if stored.len() != desired.facts.len() {
        return Err(EngineError::internal(format!(
            "facts_by_key returned {} entries for {} requested keys",
            stored.len(),
            desired.facts.len()
        )));
    }
    let mut plan = KindPlan::default();
    for (fact, stored) in desired.facts.iter().zip(stored) {
        if stored.as_ref().is_some_and(|stored| stored.key != fact.key) {
            return Err(EngineError::internal(
                "facts_by_key returned a fact with a mismatched key",
            ));
        }
        plan.add(kind, stored.as_ref(), fact)?;
    }
    Ok(plan)
}

/// Plans a rescan. `stored` has every stored fact of the kind.
pub(crate) fn plan_rescan<'a>(
    kind: &Kind,
    stored: &[StoredFact],
    desired: &DesiredFacts<'a>,
) -> Result<KindPlan<'a>, EngineError> {
    let rescan_note = desired
        .rescan_note
        .ok_or_else(|| EngineError::internal("planned a rescan without one"))?;
    let key_length = kind.key_properties().count();
    let mut stored_by_key: HashMap<&[Fingerprint], &StoredFact> =
        HashMap::with_capacity(stored.len());
    for fact in stored {
        if fact.key.len() != key_length {
            return Err(EngineError::internal(
                "facts_of_kind returned a fact with an unexpected key length",
            ));
        }
        if stored_by_key.insert(&fact.key, fact).is_some() {
            return Err(EngineError::internal(
                "facts_of_kind returned duplicate facts for the same key",
            ));
        }
    }

    let mut plan = KindPlan::default();
    for fact in &desired.facts {
        plan.add(kind, stored_by_key.get(fact.key.as_slice()).copied(), fact)?;
    }
    for fact in stored {
        let is_present = matches!(fact.content, StoredContent::Present(_));
        if is_present && !desired.index_by_key.contains_key(&fact.key) {
            plan.count(Outcome::Retracted)?;
            plan.writes.push(PlannedWrite {
                fact: Some(fact.fact),
                content: VersionContent::Retraction,
                note: rescan_note,
            });
        }
    }
    Ok(plan)
}

fn decide(
    kind: &Kind,
    stored: Option<&StoredFact>,
    desired: &DesiredFact<'_>,
) -> Result<Outcome, EngineError> {
    let present = stored.and_then(|stored| match &stored.content {
        StoredContent::Present(values) => Some(values),
        StoredContent::Retracted => None,
    });
    Ok(match (present, desired.retracted) {
        (None, true) => Outcome::Unchanged,
        (None, false) => Outcome::Added,
        (Some(_), true) => Outcome::Retracted,
        (Some(values), false) => {
            if values_equal(kind, values, desired.row)? {
                Outcome::Unchanged
            } else {
                Outcome::Changed
            }
        }
    })
}

fn values_equal(
    kind: &Kind,
    stored: &[Option<StoredValue>],
    row: BatchRow<'_>,
) -> Result<bool, EngineError> {
    if stored.len() != kind.properties.len() {
        return Err(EngineError::internal(format!(
            "stored fact has {} properties, schema expects {}",
            stored.len(),
            kind.properties.len()
        )));
    }
    for ((id, property), stored) in properties_with_ids(&kind.properties).zip(stored) {
        let incoming = value_of(row, id).map_err(EngineError::internal)?;
        let equal = value_equals(stored.as_ref(), incoming).ok_or_else(|| {
            EngineError::internal(format!(
                "stored and new value of property '{}' have different types",
                property.name
            ))
        })?;
        if !equal {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Returns `None` if only one of the values is a file.
fn value_equals(stored: Option<&StoredValue>, incoming: Value<'_>) -> Option<bool> {
    match (stored, incoming) {
        (None, Value::Missing) => Some(true),
        (None, _) | (Some(_), Value::Missing) => Some(false),
        (
            Some(StoredValue::File { folder, path, hash }),
            Value::File {
                folder: new_folder,
                path: new_path,
                meta,
            },
        ) => Some(folder.as_deref() == new_folder && path == new_path && *hash == meta.hash),
        (Some(StoredValue::File { .. }), _) | (Some(_), Value::File { .. }) => None,
        (Some(StoredValue::Fingerprint(stored)), incoming) => {
            Some(Fingerprint::of(incoming) == Some(*stored))
        }
    }
}

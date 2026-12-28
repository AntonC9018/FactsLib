//! Decides what a save writes. Pure: the caller reads the stored facts and writes the versions.

use std::collections::HashMap;

use crate::batch::BatchRow;
use crate::changes::{Action, ChangeCounts, ChangeSet};
use crate::database::{
    MadeBy, StoredContent, StoredFact, StoredValue, StoredVersion, VersionContent,
};
use crate::error::EngineError;
use crate::schema::{FactId, Kind, KindId, PropertyId, SaveNumber, VersionId, properties_with_ids};
use crate::validation::{fact_kind_of, rows_in, value_of};
use crate::value::{FileMeta, FileOrigin, Fingerprint, Value};

/// What a change set does to one fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    /// Gives it content.
    Set,
    /// Takes its content away.
    Retract,
    /// Withdraws its manual entry.
    Withdraw,
}

/// What a change set does to one fact in the end.
#[derive(Debug)]
pub(crate) struct DesiredFact<'a> {
    key: Vec<Fingerprint>,
    /// Holds only the key unless the change is [`Change::Set`].
    row: BatchRow<'a>,
    change: Change,
    note: &'a str,
}

/// What a change set does to the facts of one kind in the end.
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

    /// The keys of the facts, in the order that [`plan_by_key`] expects.
    pub(crate) fn keys(&self) -> Vec<&[Fingerprint]> {
        self.facts.iter().map(|fact| fact.key.as_slice()).collect()
    }

    /// For each fact whether its manual entry is withdrawn, in the order of [`Self::keys`].
    pub(crate) fn withdrawals(&self) -> impl Iterator<Item = bool> {
        self.facts
            .iter()
            .map(|fact| matches!(fact.change, Change::Withdraw))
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

/// Reduces `changes` to the last one of each fact, without the rerun requests. The result has one entry per kind of
/// their schema, in its order.
pub(crate) fn collect_desired(changes: &ChangeSet) -> Result<Vec<DesiredFacts<'_>>, EngineError> {
    let mut kinds: Vec<DesiredFacts<'_>> = changes
        .schema()
        .kinds()
        .iter()
        .map(|_| DesiredFacts::default())
        .collect();
    for operation in &changes.operations {
        let change = match operation.action {
            Action::Record | Action::Rescan(_) | Action::AddManualEntries => Change::Set,
            Action::Retract => Change::Retract,
            Action::WithdrawManualEntries => Change::Withdraw,
            Action::RequestRerun(_) => continue,
        };
        if let Action::Rescan(kind) = operation.action {
            *desired_of_kind(&mut kinds, kind)? = DesiredFacts {
                rescan_note: Some(&operation.note),
                ..DesiredFacts::default()
            };
        }
        for row in rows_in(&changes.rows, operation.rows.clone()) {
            let (kind_id, kind) = fact_kind_of(row).map_err(EngineError::internal)?;
            desired_of_kind(&mut kinds, kind_id)?.set(DesiredFact {
                key: key_of(kind, row)?,
                row,
                change,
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

pub(crate) fn key_of(kind: &Kind, row: BatchRow<'_>) -> Result<Vec<Fingerprint>, EngineError> {
    kind.key_properties()
        .map(|(id, property)| {
            let value = value_of(row, id).map_err(EngineError::internal)?;
            Fingerprint::of(value).ok_or_else(|| {
                EngineError::internal(format!("key property '{}' is missing", property.name))
            })
        })
        .collect()
}

/// A version to write.
#[derive(Debug)]
pub(crate) struct PlannedWrite<'a> {
    /// `None` if the fact may be new.
    pub(crate) fact: Option<FactId>,
    pub(crate) key: Vec<Fingerprint>,
    pub(crate) content: VersionContent<'a>,
    pub(crate) note: &'a str,
    pub(crate) made_by: Option<MadeBy>,
    /// The number to keep, or `None` if the version joins with this save.
    pub(crate) joined: Option<SaveNumber>,
    pub(crate) jobs_version: Option<VersionId>,
}

/// A file of a fact that does not change, with what is known about it now.
#[derive(Debug)]
pub(crate) struct KnownFile<'a> {
    pub(crate) property: PropertyId,
    pub(crate) origin: FileOrigin<'a>,
    pub(crate) path: &'a str,
    pub(crate) meta: FileMeta,
}

/// What a save does to the facts of one kind.
#[derive(Debug, Default)]
pub(crate) struct KindPlan<'a> {
    pub(crate) writes: Vec<PlannedWrite<'a>>,
    /// The facts whose manual entries are withdrawn.
    pub(crate) withdrawn: Vec<FactId>,
    /// The files that have the same content as before, but another time.
    pub(crate) known_files: Vec<KnownFile<'a>>,
    pub(crate) counts: ChangeCounts,
}

impl StoredVersion {
    /// The number that the next version of the same maker keeps. After a retraction, it joins anew.
    pub(crate) fn number_to_keep(&self) -> Option<SaveNumber> {
        matches!(self.content, StoredContent::Present(_)).then_some(self.joined)
    }
}

impl<'a> KindPlan<'a> {
    /// Plans the change of one fact that the host records. `stored` is that fact, if it is stored.
    fn change_recorded(
        &mut self,
        kind: &Kind,
        stored: Option<&StoredFact>,
        desired: &DesiredFact<'a>,
    ) -> Result<(), EngineError> {
        let version = match stored {
            Some(stored) => {
                check_key(stored, desired)?;
                let version = stored.version.as_ref();
                Some(version.ok_or_else(|| {
                    EngineError::internal("the database returned a recorded fact without a version")
                })?)
            }
            None => None,
        };
        let present = version.and_then(|version| match &version.content {
            StoredContent::Present(values) => Some(values),
            StoredContent::Retracted => None,
        });
        let (count, content) = match (desired.change, present) {
            (Change::Set, None) => (
                &mut self.counts.added,
                Some(VersionContent::Values(desired.row)),
            ),
            (Change::Set, Some(values)) if !values_equal(kind, values, desired.row)? => (
                &mut self.counts.changed,
                Some(VersionContent::Values(desired.row)),
            ),
            (Change::Retract, Some(_)) => (
                &mut self.counts.retracted,
                Some(VersionContent::Retraction(Some(desired.row))),
            ),
            (Change::Set, Some(values)) => {
                self.known_files
                    .extend(files_with_other_time(kind, values, desired.row)?);
                (&mut self.counts.unchanged, None)
            }
            (Change::Retract, None) => (&mut self.counts.unchanged, None),
            (Change::Withdraw, _) => {
                return Err(EngineError::internal("a recorded fact has a manual entry"));
            }
        };
        increment(count)?;
        self.writes.extend(content.map(|content| PlannedWrite {
            fact: stored.map(|stored| stored.fact),
            key: desired.key.clone(),
            content,
            note: desired.note,
            made_by: None,
            joined: version.and_then(StoredVersion::number_to_keep),
            jobs_version: None,
        }));
        Ok(())
    }

    /// Plans the change of the manual entry of one fact. `stored` is that fact, if it is stored, and
    /// `jobs` is what its jobs output.
    fn change_entry(
        &mut self,
        kind: &Kind,
        stored: Option<&StoredFact>,
        jobs: JobsOutput,
        desired: &DesiredFact<'a>,
    ) -> Result<(), EngineError> {
        if let Some(stored) = stored {
            check_key(stored, desired)?;
        }
        let entry = stored.and_then(|stored| stored.version.as_ref().map(|entry| (stored, entry)));
        let content = match (desired.change, entry) {
            (Change::Withdraw, Some((stored, _))) => {
                self.withdrawn.push(stored.fact);
                return increment(&mut self.counts.withdrawn_entries);
            }
            (Change::Withdraw, None) => return increment(&mut self.counts.unchanged),
            (Change::Set, _) => VersionContent::Values(desired.row),
            (Change::Retract, _) => VersionContent::Retraction(Some(desired.row)),
        };
        if let Some((_, entry)) = entry {
            let is_same = match (&entry.content, desired.change) {
                (StoredContent::Present(values), Change::Set) => {
                    values_equal(kind, values, desired.row)?
                }
                (StoredContent::Retracted, Change::Retract) => true,
                _ => false,
            };
            // The same entry again says that it is still right although the jobs changed.
            if is_same && !jobs.has_changed {
                return increment(&mut self.counts.unchanged);
            }
        }
        self.writes.push(PlannedWrite {
            fact: stored.map(|stored| stored.fact),
            key: desired.key.clone(),
            content,
            note: desired.note,
            made_by: None,
            joined: entry.and_then(|(_, entry)| entry.number_to_keep()),
            jobs_version: jobs.version,
        });
        increment(&mut self.counts.manual_entries)
    }
}

/// What the jobs of a fact output, whether or not it has a manual entry.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct JobsOutput {
    pub(crate) version: Option<VersionId>,
    /// Whether it is something else than when the current manual entry was made.
    pub(crate) has_changed: bool,
}

fn check_key(stored: &StoredFact, desired: &DesiredFact<'_>) -> Result<(), EngineError> {
    if stored.key != desired.key {
        return Err(EngineError::internal(
            "the database returned a fact with a mismatched key",
        ));
    }
    Ok(())
}

fn increment(count: &mut u32) -> Result<(), EngineError> {
    *count = count
        .checked_add(1)
        .ok_or_else(|| EngineError::internal("change count overflow"))?;
    Ok(())
}

/// Checks that the database returned an entry for everything it was asked about.
pub(crate) fn check_count<T>(returned: &[T], asked: usize) -> Result<(), EngineError> {
    if returned.len() != asked {
        return Err(EngineError::internal(format!(
            "the database returned {} entries instead of {asked}",
            returned.len()
        )));
    }
    Ok(())
}

/// Plans changes of single facts. `stored` has the stored fact, if any, of each row of `desired`.
pub(crate) fn plan_by_key<'a>(
    kind: &Kind,
    stored: &[Option<StoredFact>],
    desired: &DesiredFacts<'a>,
) -> Result<KindPlan<'a>, EngineError> {
    check_count(stored, desired.facts.len())?;
    let mut plan = KindPlan::default();
    for (fact, stored) in desired.facts.iter().zip(stored) {
        plan.change_recorded(kind, stored.as_ref(), fact)?;
    }
    Ok(plan)
}

/// Plans changes of manual entries. `stored` has the stored fact, if any, of each row of `desired`.
/// `jobs` has what is known about the jobs of those that are stored and not withdrawn.
pub(crate) fn plan_entries<'a>(
    kind: &Kind,
    stored: &[Option<StoredFact>],
    jobs: &HashMap<FactId, JobsOutput>,
    desired: &DesiredFacts<'a>,
) -> Result<KindPlan<'a>, EngineError> {
    check_count(stored, desired.facts.len())?;
    let mut plan = KindPlan::default();
    for (fact, stored) in desired.facts.iter().zip(stored) {
        let jobs = stored
            .as_ref()
            .and_then(|stored| jobs.get(&stored.fact))
            .copied()
            .unwrap_or_default();
        plan.change_entry(kind, stored.as_ref(), jobs, fact)?;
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
        plan.change_recorded(kind, stored_by_key.get(fact.key.as_slice()).copied(), fact)?;
    }
    for fact in stored {
        let joined = fact
            .version
            .as_ref()
            .and_then(StoredVersion::number_to_keep);
        if joined.is_some() && !desired.index_by_key.contains_key(&fact.key) {
            increment(&mut plan.counts.retracted)?;
            plan.writes.push(PlannedWrite {
                fact: Some(fact.fact),
                key: fact.key.clone(),
                content: VersionContent::Retraction(None),
                note: rescan_note,
                made_by: None,
                joined,
                jobs_version: None,
            });
        }
    }
    Ok(plan)
}

pub(crate) fn values_equal(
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

/// Returns the files of `row` whose saved time or [`FileMeta::hash_again`] is another. `stored` has the
/// same values otherwise.
fn files_with_other_time<'a>(
    kind: &Kind,
    stored: &[Option<StoredValue>],
    row: BatchRow<'a>,
) -> Result<Vec<KnownFile<'a>>, EngineError> {
    let mut files = Vec::new();
    for ((id, _), stored) in properties_with_ids(&kind.properties).zip(stored) {
        if let Value::File { origin, path, meta } =
            value_of(row, id).map_err(EngineError::internal)?
            && let Some(StoredValue::File(stored)) = stored
            && stored.meta != meta
        {
            files.push(KnownFile {
                property: id,
                origin,
                path,
                meta,
            });
        }
    }
    Ok(files)
}

/// Returns the indexes of the files in `content` that jobs or change sets wrote.
pub(crate) fn written_files_in(content: &VersionContent<'_>) -> Result<Vec<u32>, EngineError> {
    let VersionContent::Values(row) = content else {
        return Ok(Vec::new());
    };
    let (_, kind) = fact_kind_of(*row).map_err(EngineError::internal)?;
    let mut indexes = Vec::new();
    for (id, _) in properties_with_ids(&kind.properties) {
        if let Value::File {
            origin: FileOrigin::Written { index, .. },
            ..
        } = value_of(*row, id).map_err(EngineError::internal)?
        {
            indexes.push(index);
        }
    }
    Ok(indexes)
}

/// Returns `None` if only one of the values is a file. A file that another attempt or change set wrote is
/// another value, even with the same content. So running a job again repairs a file that was deleted.
fn value_equals(stored: Option<&StoredValue>, incoming: Value<'_>) -> Option<bool> {
    match (stored, incoming) {
        (None, Value::Missing) => Some(true),
        (None, _) | (Some(_), Value::Missing) => Some(false),
        (Some(StoredValue::File(stored)), Value::File { origin, path, meta }) => {
            Some(stored.origin() == origin && stored.path == path && stored.meta.hash == meta.hash)
        }
        (Some(StoredValue::File(_)), _) | (Some(_), Value::File { .. }) => None,
        (Some(StoredValue::Fingerprint(stored)), incoming) => {
            Some(Fingerprint::of(incoming) == Some(*stored))
        }
    }
}

/// The name of the input folder, or `None` for a written file.
fn input_folder(origin: FileOrigin<'_>) -> Option<&str> {
    match origin {
        FileOrigin::InputFolder(name) => Some(name),
        FileOrigin::Written { .. } => None,
    }
}

/// Whether two facts of `kind` have the same values, no matter what wrote their files. `None` is a fact
/// without content.
pub(crate) fn is_same_fact(
    kind: &Kind,
    left: Option<BatchRow<'_>>,
    right: Option<BatchRow<'_>>,
) -> Result<bool, EngineError> {
    let (Some(left), Some(right)) = (left, right) else {
        return Ok(left.is_none() && right.is_none());
    };
    for (id, _) in properties_with_ids(&kind.properties) {
        let left = value_of(left, id).map_err(EngineError::internal)?;
        let right = value_of(right, id).map_err(EngineError::internal)?;
        let is_same = match (left, right) {
            (
                Value::File { origin, path, meta },
                Value::File {
                    origin: other_origin,
                    path: other_path,
                    meta: other_meta,
                },
            ) => {
                input_folder(origin) == input_folder(other_origin)
                    && path == other_path
                    && meta.hash == other_meta.hash
            }
            _ => Fingerprint::of(left) == Fingerprint::of(right),
        };
        if !is_same {
            return Ok(false);
        }
    }
    Ok(true)
}

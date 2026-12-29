//! Facts that the user entered by hand: saving them, and reading them back.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::batch::{BatchRow, FactBatch};
use crate::database::{Database, Filter, ManualEntryPage, StoredManualEntry};
use crate::engine::{Engine, check_cancelled, in_read_transaction};
use crate::error::EngineError;
use crate::save_plan::{
    DesiredFacts, JobsOutput, KindPlan, check_count, is_same_fact, plan_entries,
};
use crate::schema::{FactId, Kind, KindId, PartitionId, Schema, VersionId};
use crate::validation::{unknown_kind, validate_filter};

/// A manual entry whose jobs now output something else than when it was entered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutdatedManualEntry {
    pub entry: StoredManualEntry,
    /// The row of [`OutdatedManualEntryPage::jobs_facts`] with what the jobs output then, or `None` if
    /// none output the fact.
    pub then: Option<usize>,
    /// The row with what they output now.
    pub now: Option<usize>,
}

/// One page of manual entries that may no longer be needed.
#[derive(Debug)]
pub struct OutdatedManualEntryPage {
    pub entries: Vec<OutdatedManualEntry>,
    /// One row for each entry. It has only the key if the entry is a retraction.
    pub facts: FactBatch,
    pub jobs_facts: FactBatch,
    pub next_after: Option<FactId>,
}

impl<D: Database> Engine<D> {
    /// Reads one page of the manual entries of `kind`. A filter that uses a property outside
    /// the key matches only entries with content.
    pub fn manual_entries(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<ManualEntryPage, EngineError> {
        self.check_page(max_rows, cancelled)?;
        let kind_schema = self.schema.kind(kind).ok_or_else(|| unknown_kind(kind))?;
        if let Some(filter) = filter {
            validate_filter(kind_schema, filter)?;
        }
        // The host records these.
        if self.schema.maker_of(kind).is_none() {
            return Ok(ManualEntryPage {
                entries: Vec::new(),
                facts: FactBatch::new(&self.schema),
                next_after: None,
            });
        }
        let page = self
            .database
            .manual_entries(partition, kind, filter, after, max_rows, cancelled)?;
        check_count(&page.entries, page.facts.len())?;
        Ok(page)
    }

    /// Reads the manual entries of `kind` whose jobs changed since, unless they now agree with the
    /// entry. A page can have fewer than `max_rows` although more follow.
    pub fn outdated_manual_entries(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<OutdatedManualEntryPage, EngineError> {
        self.check_page(max_rows, cancelled)?;
        let kind_schema = self.schema.kind(kind).ok_or_else(|| unknown_kind(kind))?;
        if let Some(filter) = filter {
            validate_filter(kind_schema, filter)?;
        }
        let schema = &self.schema;
        // The host records these.
        if schema.maker_of(kind).is_none() {
            return Ok(OutdatedManualEntryPage {
                entries: Vec::new(),
                facts: FactBatch::new(schema),
                jobs_facts: FactBatch::new(schema),
                next_after: None,
            });
        }
        in_read_transaction(&mut self.database, |database| {
            outdated_page(
                database,
                schema,
                partition,
                (kind, kind_schema),
                filter,
                (after, max_rows),
                cancelled,
            )
        })
    }
}

/// Finds the facts of `kind` whose manual entries are outdated.
pub(crate) fn outdated_facts<D: Database>(
    database: &mut D,
    schema: &Arc<Schema>,
    partition: PartitionId,
    kind: KindId,
    cancelled: &AtomicBool,
) -> Result<HashSet<FactId>, EngineError> {
    const MAX_ROWS: u32 = 1_000;

    let kind_schema = schema.kind(kind).ok_or_else(|| unknown_kind(kind))?;
    let mut facts = HashSet::new();
    let mut after = None;
    loop {
        let page = outdated_page(
            database,
            schema,
            partition,
            (kind, kind_schema),
            None,
            (after, MAX_ROWS),
            cancelled,
        )?;
        facts.extend(page.entries.iter().map(|outdated| outdated.entry.fact));
        after = page.next_after;
        if after.is_none() {
            return Ok(facts);
        }
    }
}

/// See [`Engine::outdated_manual_entries`].
fn outdated_page<D: Database>(
    database: &mut D,
    schema: &Arc<Schema>,
    partition: PartitionId,
    (kind, kind_schema): (KindId, &Kind),
    filter: Option<&Filter>,
    (mut after, max_rows): (Option<FactId>, u32),
    cancelled: &AtomicBool,
) -> Result<OutdatedManualEntryPage, EngineError> {
    loop {
        check_cancelled(cancelled)?;
        let all = database.manual_entries(partition, kind, filter, after, max_rows, cancelled)?;
        check_count(&all.entries, all.facts.len())?;
        after = all.next_after;
        let outputs = compare_outputs(
            database,
            partition,
            (kind, kind_schema),
            all.entries
                .iter()
                .map(|entry| (entry.fact, entry.jobs_version)),
        )?;
        let mut page = OutdatedManualEntryPage {
            entries: Vec::new(),
            facts: FactBatch::new(schema),
            jobs_facts: outputs.facts,
            next_after: after,
        };
        for ((row, entry), output) in all.entries.into_iter().enumerate().zip(outputs.compared) {
            let Some(changed) = output.changed else {
                continue;
            };
            let row = BatchRow {
                batch: &all.facts,
                row,
            };
            let entered = (!entry.is_retraction).then_some(row);
            let now = row_in(&page.jobs_facts, changed.now);
            if !is_same_fact(kind_schema, entered, now)? {
                page.facts.add_copy(row).map_err(EngineError::internal)?;
                page.entries.push(OutdatedManualEntry {
                    entry,
                    then: changed.then,
                    now: changed.now,
                });
            }
        }
        if !page.entries.is_empty() || page.next_after.is_none() {
            return Ok(page);
        }
    }
}

/// Reads the facts whose manual entries `desired` can change, and plans the changes.
pub(crate) fn plan_manual_entries<'a, D: Database>(
    database: &mut D,
    partition: PartitionId,
    kind_id: KindId,
    kind: &Kind,
    desired: &DesiredFacts<'a>,
) -> Result<KindPlan<'a>, EngineError> {
    let stored = database.facts_by_key(partition, kind_id, &desired.keys())?;
    // Withdrawing does not depend on the jobs, so it works although what they output is damaged.
    let facts: Vec<(FactId, Option<VersionId>)> = stored
        .iter()
        .zip(desired.withdrawals())
        .filter(|(_, is_withdrawn)| !is_withdrawn)
        .filter_map(|(fact, _)| fact.as_ref())
        .map(|fact| {
            let entry = fact.version.as_ref();
            (fact.fact, entry.and_then(|entry| entry.jobs_version))
        })
        .collect();
    let outputs = compare_outputs(database, partition, (kind_id, kind), facts.iter().copied())?;
    let jobs: HashMap<FactId, JobsOutput> = facts
        .iter()
        .zip(&outputs.compared)
        .map(|((fact, _), output)| {
            let jobs = JobsOutput {
                version: output.version,
                has_changed: output.changed.is_some(),
            };
            (*fact, jobs)
        })
        .collect();
    plan_entries(kind, &stored, &jobs, desired)
}

/// What the jobs of a fact output then and now, as rows of [`ComparedOutputs::facts`].
struct ChangedOutput {
    then: Option<usize>,
    now: Option<usize>,
}

struct ComparedOutput {
    /// What they output now.
    version: Option<VersionId>,
    /// `None` if the values are the same.
    changed: Option<ChangedOutput>,
}

struct ComparedOutputs {
    facts: FactBatch,
    /// One for each fact that was asked about.
    compared: Vec<ComparedOutput>,
}

/// Compares what the jobs of each fact output now with an earlier version.
fn compare_outputs<D: Database>(
    database: &mut D,
    partition: PartitionId,
    (kind_id, kind): (KindId, &Kind),
    earlier: impl Iterator<Item = (FactId, Option<VersionId>)>,
) -> Result<ComparedOutputs, EngineError> {
    let (ids, earlier): (Vec<FactId>, Vec<Option<VersionId>>) = earlier.unzip();
    let current = database.jobs_versions(partition, kind_id, &ids)?;
    check_count(&current, ids.len())?;

    let mut versions = Vec::new();
    let mut row_of = |version: Option<VersionId>| {
        version.map(|version| {
            versions.push(version);
            versions.len().saturating_sub(1)
        })
    };
    let mut compared: Vec<ComparedOutput> = current
        .into_iter()
        .zip(earlier)
        .map(|(now, then)| ComparedOutput {
            version: now,
            changed: (now != then).then(|| ChangedOutput {
                then: row_of(then),
                now: row_of(now),
            }),
        })
        .collect();
    let facts = database.versions(partition, kind_id, &versions)?;
    if facts.len() != versions.len() {
        return Err(EngineError::internal(
            "the database returned a wrong number of versions",
        ));
    }
    // Another version can have the same values, such as that of another job.
    for output in &mut compared {
        if let Some(changed) = &output.changed
            && is_same_fact(
                kind,
                row_in(&facts, changed.then),
                row_in(&facts, changed.now),
            )?
        {
            output.changed = None;
        }
    }
    Ok(ComparedOutputs { facts, compared })
}

fn row_in(facts: &FactBatch, row: Option<usize>) -> Option<BatchRow<'_>> {
    row.map(|row| BatchRow { batch: facts, row })
}

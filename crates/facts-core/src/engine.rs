//! The engine and its transactions.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::batch::{FactBatch, ValueError};
use crate::changes::{Action, ChangeCounts, ChangeSet};
use crate::database::{
    Database, DatabaseError, Filter, NewRerunRequest, Page, PartitionMode, WhichJobs,
};
use crate::error::EngineError;
use crate::file_checks::update_time;
use crate::manual_entries::plan_manual_entries;
use crate::opening::{Folders, Readiness, require_files_id};
use crate::run_lock::OpenRuns;
use crate::runs::{AnchorId, JobId};
use crate::save_plan::{
    DesiredFacts, KindPlan, KnownFile, collect_desired, key_of, plan_by_key, plan_rescan,
    written_files_in,
};
use crate::schema::{FactId, Kind, KindId, PartitionId, Schema, is_same_schema};
use crate::validation::{partition_key_of, rows_in, unknown_kind, validate_filter};
use crate::value::{Fingerprint, Timestamp};
use crate::version_writer::VersionWriter;

/// Coordinates schema checks, partitions, reads, and transactional saves.
#[derive(Debug)]
pub struct Engine<D> {
    pub(crate) database: D,
    /// Shared, so that the batches, pages and change sets of a closed engine never read freed memory
    /// (ADR 0031). Clone it once for each of them, never for each value.
    pub(crate) schema: Arc<Schema>,
    pub(crate) folders: Folders,
    pub(crate) readiness: Readiness,
    pub(crate) open_runs: OpenRuns,
    pub(crate) shuffle_seed: Option<u64>,
}

impl<D: Database> Engine<D> {
    pub(crate) fn new(database: D, schema: Arc<Schema>, folders: Folders) -> Self {
        Self {
            database,
            schema,
            folders,
            readiness: Readiness::NeedsMigration,
            open_runs: OpenRuns::new(),
            shuffle_seed: None,
        }
    }

    /// Shuffles every set that a job reads, the same way each time for the same seed. For tests.
    pub fn shuffle_sets(&mut self, seed: u64) {
        self.shuffle_seed = Some(seed);
    }

    /// Returns the schema this engine was opened with.
    #[must_use]
    pub fn schema(&self) -> &Arc<Schema> {
        &self.schema
    }

    /// Opens, creates, or opens-or-creates a partition matching `key`.
    pub fn open_partition(
        &mut self,
        key: &FactBatch,
        mode: PartitionMode,
    ) -> Result<PartitionId, EngineError> {
        self.require_ready()?;
        let key = partition_key_of(&self.schema, key)?;

        // Only creating needs a write transaction.
        if mode != PartitionMode::Create {
            if let Some(existing) = self.database.find_partition(&key)? {
                return Ok(existing);
            }
            if mode == PartitionMode::Open {
                return Err(EngineError::PartitionNotFound);
            }
        }
        in_transaction(&mut self.database, |database| {
            if let Some(existing) = database.find_partition(&key)? {
                return if mode == PartitionMode::Create {
                    Err(EngineError::PartitionExists)
                } else {
                    Ok(existing)
                };
            }
            let id = PartitionId(database.take_ids(1)?);
            database.insert_partition(id, &key)?;
            Ok(id)
        })
    }

    /// Returns the partition with this key, if there is one.
    pub fn find_partition(&mut self, key: &FactBatch) -> Result<Option<PartitionId>, EngineError> {
        self.require_ready()?;
        let key = partition_key_of(&self.schema, key)?;
        Ok(self.database.find_partition(&key)?)
    }

    /// Reads one page of current facts for `kind` in `partition`.
    pub fn current_page(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<Page, EngineError> {
        self.check_page(max_rows, cancelled)?;
        let kind_schema = self.schema.kind(kind).ok_or_else(|| unknown_kind(kind))?;
        if let Some(filter) = filter {
            validate_filter(kind_schema, filter)?;
        }

        Ok(self
            .database
            .current_page(partition, kind, filter, after, max_rows, cancelled)?)
    }

    /// Applies `changes` to `partition` in a single transaction.
    pub fn save(
        &mut self,
        partition: PartitionId,
        changes: &ChangeSet,
        recorded_at: Timestamp,
        cancelled: &AtomicBool,
    ) -> Result<ChangeCounts, EngineError> {
        self.require_ready()?;
        check_cancelled(cancelled)?;
        if !is_same_schema(changes.schema(), &self.schema) {
            return Err(ValueError::new("change set schema does not match engine schema").into());
        }

        if changes.operations.is_empty() {
            return Ok(ChangeCounts::default());
        }

        let desired = collect_desired(changes)?;
        in_transaction(&mut self.database, |database| {
            if let Some(files) = &changes.files {
                require_files_id(database, files.files_folder())?;
            }
            let schema = changes.schema();
            let mut writer = VersionWriter::new(database, partition, recorded_at, cancelled);
            let mut counts = ChangeCounts::default();
            let mut saved_files = Vec::new();
            // A manual entry remembers what the jobs output, which depends on the kinds before it.
            for (kind_id, kind) in schema.kinds_in_order()? {
                let Some(desired) = desired.get(kind_id.index()).filter(|kind| !kind.is_empty())
                else {
                    continue;
                };
                check_cancelled(cancelled)?;
                let plan = if schema.maker_of(kind_id).is_some() {
                    plan_manual_entries(writer.database(), partition, kind_id, kind, desired)?
                } else {
                    plan_kind(writer.database(), partition, kind_id, kind, desired)?
                };
                counts = counts
                    .checked_add(plan.counts)
                    .ok_or_else(|| EngineError::internal("change count overflow"))?;
                for write in &plan.writes {
                    saved_files.extend(written_files_in(&write.content)?);
                }
                writer.write(kind_id, plan.writes)?;
                update_files(writer.database(), schema, partition, &plan.known_files)?;
                if !plan.withdrawn.is_empty() {
                    writer.database().withdraw_manual_entries(
                        partition,
                        kind_id,
                        &plan.withdrawn,
                    )?;
                }
            }
            check_cancelled(cancelled)?;
            // The other changes can make a job exist.
            counts.rerun_requests = request_reruns(database, partition, changes, recorded_at)?;
            check_cancelled(cancelled)?;
            // Before the commit, because one that fails may still have saved them.
            if let Some(files) = &changes.files {
                files.keep(saved_files);
            }
            Ok(counts)
        })
    }

    /// Checks what every read of a page needs.
    pub(crate) fn check_page(
        &self,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<(), EngineError> {
        self.require_ready()?;
        check_cancelled(cancelled)?;
        if max_rows == 0 {
            return Err(ValueError::new("max_rows must be greater than zero").into());
        }
        Ok(())
    }
}

/// Commits what `body` did, or rolls it back if it or the commit fails.
pub(crate) fn in_transaction<D: Database, T>(
    database: &mut D,
    body: impl FnOnce(&mut D) -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    database.begin()?;
    end_transaction(database, body)
}

/// Runs `body`, which only reads, so that everything it reads is from the same moment.
pub(crate) fn in_read_transaction<D: Database, T>(
    database: &mut D,
    body: impl FnOnce(&mut D) -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    database.begin_read()?;
    end_transaction(database, body)
}

fn end_transaction<D: Database, T>(
    database: &mut D,
    body: impl FnOnce(&mut D) -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    let result = body(database).and_then(|value| {
        database.commit()?;
        Ok(value)
    });
    result.map_err(|cause| after_roll_back(cause, database.roll_back()))
}

fn after_roll_back(cause: EngineError, roll_back: Result<(), DatabaseError>) -> EngineError {
    match roll_back {
        Ok(()) => cause,
        Err(roll_back) => EngineError::RollBackFailed {
            cause: Box::new(cause),
            roll_back,
        },
    }
}

/// Reads the stored facts that `desired` can change, and plans the changes.
fn plan_kind<'a, D: Database>(
    database: &mut D,
    partition: PartitionId,
    kind_id: KindId,
    kind: &Kind,
    desired: &DesiredFacts<'a>,
) -> Result<KindPlan<'a>, EngineError> {
    if desired.is_rescan() {
        let stored = database.facts_of_kind(partition, kind_id)?;
        plan_rescan(kind, &stored, desired)
    } else {
        let stored = database.facts_by_key(partition, kind_id, &desired.keys())?;
        plan_by_key(kind, &stored, desired)
    }
}

/// Updates the times of files whose content is still the same.
fn update_files<D: Database>(
    database: &mut D,
    schema: &Schema,
    partition: PartitionId,
    files: &[KnownFile<'_>],
) -> Result<(), EngineError> {
    for file in files {
        update_time(
            database,
            schema,
            partition,
            (file.origin, file.path),
            &file.meta,
        )?;
    }
    Ok(())
}

/// Finds the jobs that `changes` requests to run again, and saves the requests.
fn request_reruns<D: Database>(
    database: &mut D,
    partition: PartitionId,
    changes: &ChangeSet,
    requested_at: Timestamp,
) -> Result<u32, EngineError> {
    let mut requests = Vec::new();
    for operation in &changes.operations {
        let Action::RequestRerun(rule_id) = operation.action else {
            continue;
        };
        let rule = changes
            .schema()
            .rule(rule_id)
            .ok_or_else(|| EngineError::internal("a rerun request has an unknown rule"))?;
        let mut anchors = match rule.anchor() {
            Some((_, anchor)) => {
                let kind = changes
                    .schema()
                    .kind(anchor.kind)
                    .ok_or_else(|| EngineError::internal("an anchor has an unknown kind"))?;
                let keys = rows_in(&changes.rows, operation.rows.clone())
                    .map(|row| key_of(kind, row))
                    .collect::<Result<Vec<_>, _>>()?;
                let keys: Vec<&[Fingerprint]> = keys.iter().map(Vec::as_slice).collect();
                database
                    .find_facts(partition, anchor.kind, &keys)?
                    .into_iter()
                    .map(|fact| fact.map(|fact| AnchorId(fact.0)))
                    .collect::<Option<Vec<_>>>()
                    .ok_or(EngineError::JobNotFound(rule_id))?
            }
            None => vec![AnchorId(partition.0)],
        };
        // One call can name a job more than once.
        anchors.sort_unstable_by_key(|anchor| anchor.0);
        anchors.dedup();
        let jobs = database.jobs(partition, rule_id, WhichJobs::Of(&anchors))?;
        if jobs.len() != anchors.len() {
            return Err(EngineError::JobNotFound(rule_id));
        }
        requests.extend(jobs.iter().map(|job| NewRerunRequest {
            job: JobId {
                rule: rule_id,
                anchor: job.anchor,
            },
            after: job.latest_attempt.as_ref().map(|attempt| attempt.attempt),
            note: &operation.note,
            requested_at,
        }));
    }
    if !requests.is_empty() {
        database.insert_rerun_requests(&requests)?;
    }
    u32::try_from(requests.len())
        .map_err(|err| EngineError::internal(format!("too many rerun requests: {err}")))
}

pub(crate) fn check_cancelled(cancelled: &AtomicBool) -> Result<(), EngineError> {
    if cancelled.load(Ordering::Acquire) {
        return Err(EngineError::Cancelled);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_roll_back_keeps_the_original_error() {
        let error = after_roll_back(EngineError::PartitionExists, Err(DatabaseError::Busy));
        assert_eq!(
            error.to_string(),
            "partition already exists; rolling back failed too: database is busy"
        );
        assert!(matches!(
            error,
            EngineError::RollBackFailed { cause, roll_back: DatabaseError::Busy }
                if matches!(*cause, EngineError::PartitionExists)
        ));
        assert!(matches!(
            after_roll_back(EngineError::Cancelled, Ok(())),
            EngineError::Cancelled
        ));
    }
}

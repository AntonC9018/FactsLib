//! The engine and its transactions.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::batch::{FactBatch, ValueError};
use crate::changes::{ChangeCounts, ChangeSet};
use crate::database::{Database, DatabaseError, Filter, NewVersion, Page, PartitionMode};
use crate::error::EngineError;
use crate::run_lock::OpenRuns;
use crate::save_plan::{
    DesiredFacts, KindPlan, PlannedWrite, collect_desired, plan_by_key, plan_rescan,
};
use crate::schema::{FactId, Kind, KindId, PartitionId, Schema, VersionId, is_same_schema};
use crate::schema_difference::check_same_declarations;
use crate::validation::{partition_key_of, unknown_kind, validate_filter};
use crate::value::Timestamp;

/// Coordinates schema checks, partitions, reads, and transactional saves.
#[derive(Debug)]
pub struct Engine<D> {
    pub(crate) database: D,
    /// Shared, so that the batches, pages and change sets of a closed engine never read freed memory
    /// (ADR 0031). Clone it once for each of them, never for each value.
    pub(crate) schema: Arc<Schema>,
    needs_migration: bool,
    pub(crate) open_runs: OpenRuns,
}

impl<D: Database> Engine<D> {
    /// Opens an engine over `database` for `schema`, checking whether migration is needed.
    pub fn open(mut database: D, schema: Arc<Schema>) -> Result<Self, EngineError> {
        schema.validate()?;
        let needs_migration = match database.read_schema()? {
            Some(saved) => check_same_declarations(&schema, &saved).is_err(),
            None => true,
        };
        Ok(Self {
            database,
            schema,
            needs_migration,
            open_runs: OpenRuns::new(),
        })
    }

    /// Returns the schema this engine was opened with.
    #[must_use]
    pub fn schema(&self) -> &Arc<Schema> {
        &self.schema
    }

    /// Returns `true` when the database has no schema or a different schema.
    #[must_use]
    pub fn needs_migration(&self) -> bool {
        self.needs_migration
    }

    /// Creates tables for an empty database, or refuses if a different schema is already saved.
    pub fn migrate(&mut self) -> Result<(), EngineError> {
        if !self.needs_migration {
            return Ok(());
        }
        let schema = &self.schema;
        in_transaction(&mut self.database, |database| {
            // Another process may have migrated the database since it was opened.
            match database.read_schema()? {
                Some(saved) => {
                    check_same_declarations(schema, &saved).map_err(EngineError::MigrationRefused)
                }
                None => Ok(database.create_tables(schema)?),
            }
        })?;
        self.needs_migration = false;
        Ok(())
    }

    /// Opens, creates, or opens-or-creates a partition matching `key`.
    pub fn open_partition(
        &mut self,
        key: &FactBatch,
        mode: PartitionMode,
    ) -> Result<PartitionId, EngineError> {
        self.require_migrated()?;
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
        self.require_migrated()?;
        check_cancelled(cancelled)?;
        let kind_schema = self.schema.kind(kind).ok_or_else(|| unknown_kind(kind))?;
        if max_rows == 0 {
            return Err(ValueError::new("max_rows must be greater than zero").into());
        }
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
        self.require_migrated()?;
        check_cancelled(cancelled)?;
        if !is_same_schema(changes.schema(), &self.schema) {
            return Err(ValueError::new("change set schema does not match engine schema").into());
        }

        let desired = collect_desired(changes)?;
        if desired.iter().all(DesiredFacts::is_empty) {
            return Ok(ChangeCounts::default());
        }

        in_transaction(&mut self.database, |database| {
            let mut counts = ChangeCounts::default();
            let mut writes = Vec::new();
            for ((kind_id, kind), desired) in changes.schema().kinds_with_ids().zip(&desired) {
                if desired.is_empty() {
                    continue;
                }
                check_cancelled(cancelled)?;
                let plan = plan_kind(database, partition, kind_id, kind, desired)?;
                counts = counts
                    .checked_add(plan.counts)
                    .ok_or_else(|| EngineError::internal("change count overflow"))?;
                if !plan.writes.is_empty() {
                    writes.push((kind_id, plan.writes));
                }
            }
            write_versions(database, partition, writes, recorded_at, cancelled)?;
            check_cancelled(cancelled)?;
            Ok(counts)
        })
    }

    pub(crate) fn require_migrated(&self) -> Result<(), EngineError> {
        if self.needs_migration {
            return Err(EngineError::NeedsMigration);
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

/// Gives each write an id and inserts it. A new fact gets the id of its first version.
pub(crate) fn write_versions<D: Database>(
    database: &mut D,
    partition: PartitionId,
    kinds: Vec<(KindId, Vec<PlannedWrite<'_>>)>,
    recorded_at: Timestamp,
    cancelled: &AtomicBool,
) -> Result<(), EngineError> {
    if kinds.is_empty() {
        return Ok(());
    }
    check_cancelled(cancelled)?;
    let count: usize = kinds.iter().map(|(_, writes)| writes.len()).sum();
    let count = u32::try_from(count)
        .map_err(|err| EngineError::internal(format!("too many versions in one save: {err}")))?;
    let first_id = database.take_ids(count)?;
    let end = first_id
        .checked_add(i64::from(count))
        .ok_or_else(|| EngineError::internal("id space overflow"))?;
    let mut ids = first_id..end;

    for (kind, writes) in kinds {
        check_cancelled(cancelled)?;
        let versions = writes
            .into_iter()
            .map(|write| {
                let id = ids
                    .next()
                    .ok_or_else(|| EngineError::internal("took too few ids"))?;
                Ok(NewVersion {
                    version: VersionId(id),
                    fact: write.fact.unwrap_or(FactId(id)),
                    content: write.content,
                    note: write.note,
                    recorded_at,
                    made_by: write.made_by,
                })
            })
            .collect::<Result<Vec<_>, EngineError>>()?;
        database.insert_versions(partition, kind, &versions)?;
    }
    Ok(())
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

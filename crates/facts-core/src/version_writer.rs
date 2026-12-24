//! Writes the versions of one save.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use crate::database::{Database, NewVersion};
use crate::engine::check_cancelled;
use crate::error::EngineError;
use crate::save_plan::PlannedWrite;
use crate::schema::{FactId, KindId, PartitionId, SaveNumber, VersionId};
use crate::value::{Fingerprint, Timestamp};

/// Gives versions their ids, and all of them the number of the same save.
#[derive(Debug)]
pub(crate) struct VersionWriter<'a, D> {
    database: &'a mut D,
    partition: PartitionId,
    recorded_at: Timestamp,
    cancelled: &'a AtomicBool,
    /// `None` until something is written, so that a save that changes nothing takes no number.
    number: Option<SaveNumber>,
}

impl<'a, D: Database> VersionWriter<'a, D> {
    pub(crate) fn new(
        database: &'a mut D,
        partition: PartitionId,
        recorded_at: Timestamp,
        cancelled: &'a AtomicBool,
    ) -> Self {
        Self {
            database,
            partition,
            recorded_at,
            cancelled,
            number: None,
        }
    }

    pub(crate) fn database(&mut self) -> &mut D {
        self.database
    }

    /// Inserts versions of `kind`. A new fact gets the id of its first version.
    pub(crate) fn write(
        &mut self,
        kind: KindId,
        writes: Vec<PlannedWrite<'_>>,
    ) -> Result<(), EngineError> {
        if writes.is_empty() {
            return Ok(());
        }
        check_cancelled(self.cancelled)?;
        let number = match self.number {
            Some(number) => number,
            None => *self.number.insert(self.database.take_save_number()?),
        };
        let count = u32::try_from(writes.len())
            .map_err(|err| EngineError::internal(format!("too many versions in a save: {err}")))?;
        let first_id = self.database.take_ids(count)?;
        let end = first_id
            .checked_add(i64::from(count))
            .ok_or_else(|| EngineError::internal("id space overflow"))?;

        // Several jobs can output the same new fact.
        let mut new_facts: HashMap<Vec<Fingerprint>, FactId> = HashMap::new();
        let versions: Vec<NewVersion<'_>> = (first_id..end)
            .zip(writes)
            .map(|(id, write)| NewVersion {
                version: VersionId(id),
                fact: write
                    .fact
                    .unwrap_or_else(|| *new_facts.entry(write.key.clone()).or_insert(FactId(id))),
                key: write.key,
                content: write.content,
                note: write.note,
                recorded_at: self.recorded_at,
                made_by: write.made_by,
                joined: write.joined.unwrap_or(number),
                jobs_version: write.jobs_version,
            })
            .collect();
        Ok(self
            .database
            .insert_versions(self.partition, kind, &versions)?)
    }
}

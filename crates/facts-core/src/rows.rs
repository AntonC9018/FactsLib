//! Facts that a result names, which are read at once.

use std::collections::HashMap;
use std::hash::Hash as MapKey;
use std::sync::atomic::AtomicBool;

use crate::batch::FactBatch;
use crate::database::Database;
use crate::engine::check_cancelled;
use crate::error::EngineError;
use crate::rules::RuleId;
use crate::runs::JobId;
use crate::schema::{FactId, KindId, PartitionId, Schema, VersionId};

/// Where a fact is in a list of batches, such as [`crate::CollisionPage::job_keys`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowPosition {
    pub batch: usize,
    pub row: usize,
}

/// A job, with the key of its anchor fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobReference {
    pub rule: RuleId,
    /// `None` if the rule has no anchor.
    pub key: Option<RowPosition>,
}

/// The ids of facts or of versions, each once.
#[derive(Debug)]
pub(crate) struct ToRead<Id> {
    kinds: Vec<(KindId, Vec<Id>)>,
    positions: HashMap<(KindId, Id), RowPosition>,
}

impl<Id> Default for ToRead<Id> {
    fn default() -> Self {
        Self {
            kinds: Vec::new(),
            positions: HashMap::new(),
        }
    }
}

impl<Id: Copy + Eq + MapKey> ToRead<Id> {
    /// Returns where the fact is once all are read.
    pub(crate) fn add(&mut self, kind: KindId, id: Id) -> RowPosition {
        if let Some(position) = self.positions.get(&(kind, id)) {
            return *position;
        }
        let known = self.kinds.iter().position(|(other, _)| *other == kind);
        let batch = known.unwrap_or(self.kinds.len());
        if known.is_none() {
            self.kinds.push((kind, Vec::new()));
        }
        let mut row = 0;
        if let Some((_, ids)) = self.kinds.get_mut(batch) {
            row = ids.len();
            ids.push(id);
        }
        let position = RowPosition { batch, row };
        self.positions.insert((kind, id), position);
        position
    }

    fn read_each(
        self,
        cancelled: &AtomicBool,
        mut read: impl FnMut(KindId, &[Id]) -> Result<FactBatch, EngineError>,
    ) -> Result<Vec<(KindId, FactBatch)>, EngineError> {
        self.kinds
            .into_iter()
            .map(|(kind, ids)| {
                check_cancelled(cancelled)?;
                let facts = read(kind, &ids)?;
                if facts.len() != ids.len() {
                    return Err(EngineError::internal(format!(
                        "the database returned {} facts instead of {}",
                        facts.len(),
                        ids.len()
                    )));
                }
                Ok((kind, facts))
            })
            .collect()
    }
}

impl ToRead<FactId> {
    /// Adds the key of a job.
    pub(crate) fn add_job(
        &mut self,
        schema: &Schema,
        job: JobId,
    ) -> Result<JobReference, EngineError> {
        let rule = schema
            .rule(job.rule)
            .ok_or_else(|| EngineError::internal("a job has an unknown rule"))?;
        let anchor = rule.anchor();
        Ok(JobReference {
            rule: job.rule,
            key: anchor.map(|(_, anchor)| self.add(anchor.kind, FactId(job.anchor.0))),
        })
    }

    pub(crate) fn read_keys<D: Database>(
        self,
        database: &mut D,
        partition: PartitionId,
        cancelled: &AtomicBool,
    ) -> Result<Vec<(KindId, FactBatch)>, EngineError> {
        self.read_each(cancelled, |kind, facts| {
            Ok(database.keys(partition, kind, facts)?)
        })
    }
}

impl ToRead<VersionId> {
    pub(crate) fn read_versions<D: Database>(
        self,
        database: &mut D,
        partition: PartitionId,
        cancelled: &AtomicBool,
    ) -> Result<Vec<(KindId, FactBatch)>, EngineError> {
        self.read_each(cancelled, |kind, versions| {
            Ok(database.versions(partition, kind, versions)?)
        })
    }
}

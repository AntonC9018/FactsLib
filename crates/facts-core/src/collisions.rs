//! Facts that several jobs output.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::batch::{BatchRow, FactBatch};
use crate::database::{Database, Filter, StoredCandidate};
use crate::engine::{Engine, in_read_transaction};
use crate::error::EngineError;
use crate::rules::RuleId;
use crate::runs::JobId;
use crate::save_plan::is_same_fact;
use crate::schema::{FactId, KindId, PartitionId, Schema};
use crate::validation::{rows_in, unknown_kind, validate_key_filter};

/// A fact that several jobs output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collision {
    /// Which of [`CollisionPage::candidates`] are its own: the holder, and then the others in the order
    /// in which they would take over.
    pub candidates: Range<usize>,
    /// Whether they have different values.
    pub differs: bool,
    /// Whether the user entered the fact, so that none of the candidates counts.
    pub has_manual_entry: bool,
}

/// Where a fact is in a list of batches, such as [`CollisionPage::job_keys`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowPosition {
    pub batch: usize,
    pub row: usize,
}

/// A job that outputs a fact that others output too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub rule: RuleId,
    /// `None` if the rule has no anchor.
    pub job_key: Option<RowPosition>,
}

/// One page of collisions.
#[derive(Debug)]
pub struct CollisionPage {
    pub collisions: Vec<Collision>,
    /// The key of the fact of each collision.
    pub keys: FactBatch,
    pub candidates: Vec<Candidate>,
    /// What each candidate says that the fact is.
    pub facts: FactBatch,
    /// The keys of the candidates' jobs, by the kind of their anchor facts.
    pub job_keys: Vec<(KindId, FactBatch)>,
    pub next_after: Option<FactId>,
}

impl<D: Database> Engine<D> {
    /// Reads one page of the facts of `kind` that several jobs output. `filter` can only use the key.
    pub fn collisions(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<CollisionPage, EngineError> {
        self.check_page(max_rows, cancelled)?;
        let kind_schema = self.schema.kind(kind).ok_or_else(|| unknown_kind(kind))?;
        if let Some(filter) = filter {
            validate_key_filter(kind_schema, filter)?;
        }
        let schema = &self.schema;
        // The host records these.
        if schema.maker_of(kind).is_none() {
            return Ok(CollisionPage {
                collisions: Vec::new(),
                keys: FactBatch::new(schema),
                candidates: Vec::new(),
                facts: FactBatch::new(schema),
                job_keys: Vec::new(),
                next_after: None,
            });
        }
        in_read_transaction(&mut self.database, |database| {
            let found = database.collisions(partition, kind, filter, after, max_rows, cancelled)?;
            let stored: Vec<StoredCandidate> = found
                .collisions
                .iter()
                .flat_map(|collision| collision.candidates.iter().copied())
                .collect();
            let versions: Vec<_> = stored.iter().map(|candidate| candidate.version).collect();
            let facts = database.versions(partition, kind, &versions)?;
            if facts.len() != versions.len() {
                return Err(EngineError::internal(
                    "the database returned a wrong number of versions",
                ));
            }
            let jobs: Vec<_> = stored.iter().map(|candidate| candidate.job).collect();
            let jobs = read_jobs(database, partition, schema, &jobs)?;

            let mut keys = FactBatch::new(schema);
            let mut collisions = Vec::with_capacity(found.collisions.len());
            let mut start = 0_usize;
            for collision in found.collisions {
                let end = start.saturating_add(collision.candidates.len());
                let holder = BatchRow {
                    batch: &facts,
                    row: start,
                };
                keys.add_key_copy(holder).map_err(EngineError::internal)?;
                let mut differs = false;
                for other in rows_in(&facts, start..end).skip(1) {
                    differs |= !is_same_fact(kind_schema, Some(holder), Some(other))?;
                }
                collisions.push(Collision {
                    candidates: start..end,
                    differs,
                    has_manual_entry: collision.has_manual_entry,
                });
                start = end;
            }
            Ok(CollisionPage {
                collisions,
                keys,
                candidates: jobs.candidates,
                facts,
                job_keys: jobs.keys,
                next_after: found.next_after,
            })
        })
    }
}

/// Jobs with the keys of their anchor facts.
pub(crate) struct Jobs {
    pub(crate) candidates: Vec<Candidate>,
    pub(crate) keys: Vec<(KindId, FactBatch)>,
}

/// Reads the keys of `jobs`, whose anchor facts must be current.
pub(crate) fn read_jobs<D: Database>(
    database: &mut D,
    partition: PartitionId,
    schema: &Arc<Schema>,
    jobs: &[JobId],
) -> Result<Jobs, EngineError> {
    let mut anchors: Vec<(KindId, Vec<FactId>)> = Vec::new();
    let candidates = jobs
        .iter()
        .map(|job| {
            let rule = schema
                .rule(job.rule)
                .ok_or_else(|| EngineError::internal("a candidate has an unknown rule"))?;
            let job_key = rule.anchor().map(|(_, anchor)| {
                let batch = anchors
                    .iter()
                    .position(|(kind, _)| *kind == anchor.kind)
                    .unwrap_or_else(|| {
                        anchors.push((anchor.kind, Vec::new()));
                        anchors.len().saturating_sub(1)
                    });
                let mut row = 0;
                if let Some((_, facts)) = anchors.get_mut(batch) {
                    row = facts.len();
                    facts.push(FactId(job.anchor.0));
                }
                RowPosition { batch, row }
            });
            Ok(Candidate {
                rule: job.rule,
                job_key,
            })
        })
        .collect::<Result<Vec<_>, EngineError>>()?;
    let keys = anchors
        .into_iter()
        .map(|(kind, ids)| {
            let facts = database.facts_by_id(partition, kind, &ids)?;
            let mut keys = FactBatch::new(schema);
            for row in rows_in(&facts, 0..facts.len()) {
                keys.add_key_copy(row).map_err(EngineError::internal)?;
            }
            Ok((kind, keys))
        })
        .collect::<Result<Vec<_>, EngineError>>()?;
    Ok(Jobs { candidates, keys })
}

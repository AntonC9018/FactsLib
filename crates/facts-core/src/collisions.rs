//! Facts that several jobs output.

use std::ops::Range;
use std::sync::atomic::AtomicBool;

use crate::batch::{BatchRow, FactBatch};
use crate::database::{Database, Filter, StoredCandidate};
use crate::engine::{Engine, check_cancelled, in_read_transaction};
use crate::error::EngineError;
use crate::rows::{JobReference, ToRead};
use crate::save_plan::is_same_fact;
use crate::schema::{FactId, KindId, PartitionId};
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

/// One page of collisions.
#[derive(Debug)]
pub struct CollisionPage {
    pub collisions: Vec<Collision>,
    /// The key of the fact of each collision.
    pub keys: FactBatch,
    pub candidates: Vec<JobReference>,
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
            check_cancelled(cancelled)?;
            let facts = database.versions(partition, kind, &versions)?;
            if facts.len() != versions.len() {
                return Err(EngineError::internal(
                    "the database returned a wrong number of versions",
                ));
            }
            let mut job_keys = ToRead::default();
            let candidates = stored
                .iter()
                .map(|candidate| job_keys.add_job(schema, candidate.job))
                .collect::<Result<_, _>>()?;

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
                candidates,
                facts,
                job_keys: job_keys.read_keys(database, partition, cancelled)?,
                next_after: found.next_after,
            })
        })
    }
}

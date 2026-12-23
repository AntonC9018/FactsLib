//! Decides what finishing a chunk writes. Pure: the caller reads the stored facts and writes the
//! versions.

use std::collections::{HashMap, HashSet};

use crate::chunk::{EndedJob, Outcome};
use crate::database::{MadeBy, StoredContent, StoredFact};
use crate::error::EngineError;
use crate::runs::{
    AnchorId, AttemptEnding, AttemptFailure, AttemptId, ChunkCounts, FailureKind, JobId,
};
use crate::save_plan::{DesiredFact, KindPlan, PlannedWrite, check_one_per_key, key_of};
use crate::schema::{KindId, Schema};
use crate::validation::fact_kind_of;
use crate::value::Fingerprint;

/// A fact in the result of a job, and what is stored under its key.
#[derive(Debug)]
struct ResultFact<'a> {
    kind: KindId,
    desired: DesiredFact<'a>,
    stored: Option<StoredFact>,
}

/// A job at the end of its chunk, with its result compared to what is stored.
#[derive(Debug)]
struct JobResult<'a> {
    job: JobId,
    attempt: AttemptId,
    /// What the job ends with, unless its facts are refused.
    ending: AttemptEnding,
    facts: Vec<ResultFact<'a>>,
}

/// The results of a chunk.
#[derive(Debug)]
pub(crate) struct ChunkResults<'a>(Vec<JobResult<'a>>);

/// What finishing a chunk writes.
#[derive(Debug, Default)]
pub(crate) struct ChunkPlan<'a> {
    pub(crate) writes: Vec<(KindId, Vec<PlannedWrite<'a>>)>,
    pub(crate) endings: Vec<(AttemptId, AttemptEnding)>,
    pub(crate) counts: ChunkCounts,
}

impl<'a> ChunkResults<'a> {
    /// `changed` has the jobs that would now read something else than they did.
    pub(crate) fn new(
        jobs: impl Iterator<Item = EndedJob<'a>>,
        changed: &HashSet<AnchorId>,
    ) -> Result<Self, EngineError> {
        let results = jobs.map(|job| {
            let made_by = MadeBy {
                job: job.id,
                attempt: job.attempt,
            };
            let (ending, rows) = match job.outcome {
                Outcome::Completed(_) if changed.contains(&job.id.anchor) => {
                    (AttemptEnding::Rejected, Vec::new())
                }
                Outcome::Completed(rows) => (AttemptEnding::Accepted, rows),
                Outcome::Ended(ending) => (ending, Vec::new()),
            };
            let facts = rows.into_iter().map(|row| {
                let (kind_id, kind) = fact_kind_of(row).map_err(EngineError::internal)?;
                Ok(ResultFact {
                    kind: kind_id,
                    desired: DesiredFact {
                        key: key_of(kind, row)?,
                        row,
                        retracted: false,
                        note: "",
                        made_by: Some(made_by),
                    },
                    stored: None,
                })
            });
            Ok(JobResult {
                job: job.id,
                attempt: job.attempt,
                ending,
                facts: facts.collect::<Result<_, EngineError>>()?,
            })
        });
        Ok(Self(results.collect::<Result<_, EngineError>>()?))
    }

    /// The keys of all facts of `kind`, in the order that [`Self::set_stored`] expects.
    pub(crate) fn keys(&self, kind: KindId) -> Vec<&[Fingerprint]> {
        self.0
            .iter()
            .flat_map(|result| &result.facts)
            .filter(|fact| fact.kind == kind)
            .map(|fact| fact.desired.key.as_slice())
            .collect()
    }

    /// Sets what is stored under each of [`Self::keys`].
    pub(crate) fn set_stored(
        &mut self,
        kind: KindId,
        stored: Vec<Option<StoredFact>>,
    ) -> Result<(), EngineError> {
        check_one_per_key(&stored, self.keys(kind).len())?;
        let facts = self
            .0
            .iter_mut()
            .flat_map(|result| &mut result.facts)
            .filter(|fact| fact.kind == kind);
        for (fact, stored) in facts.zip(stored) {
            fact.stored = stored;
        }
        Ok(())
    }

    /// Accepts or refuses each result as a whole.
    pub(crate) fn plan(self, schema: &Schema) -> Result<ChunkPlan<'a>, EngineError> {
        let mut plan = ChunkPlan::default();
        let mut kinds: Vec<(KindId, KindPlan<'a>)> = Vec::new();
        // The jobs of this chunk that output facts, by the facts.
        let mut takers: HashMap<(KindId, Vec<Fingerprint>), JobId> = HashMap::new();
        for result in self.0 {
            let taken = result.facts.iter().find_map(|fact| {
                let taker = takers.get(&(fact.kind, fact.desired.key.clone())).copied();
                let maker = taker.or_else(|| maker_of_present(fact.stored.as_ref()));
                maker
                    .filter(|&maker| maker != result.job)
                    .map(|maker| (fact.kind, maker))
            });
            let ending = match taken {
                Some((kind, maker)) => key_taken(schema, kind, maker),
                None => result.ending,
            };
            if taken.is_none() {
                for fact in result.facts {
                    let kind = schema
                        .kind(fact.kind)
                        .ok_or_else(|| EngineError::internal("a result has an unknown kind"))?;
                    plan_of(&mut kinds, fact.kind)?.add(
                        kind,
                        fact.stored.as_ref(),
                        &fact.desired,
                    )?;
                    takers.insert((fact.kind, fact.desired.key), result.job);
                }
            }
            plan.counts.add(&ending)?;
            plan.endings.push((result.attempt, ending));
        }
        plan.writes = kinds
            .into_iter()
            .map(|(kind, plan)| (kind, plan.writes))
            .filter(|(_, writes)| !writes.is_empty())
            .collect();
        Ok(plan)
    }
}

fn plan_of<'a, 'b>(
    kinds: &'b mut Vec<(KindId, KindPlan<'a>)>,
    kind: KindId,
) -> Result<&'b mut KindPlan<'a>, EngineError> {
    let index = kinds
        .iter()
        .position(|(other, _)| *other == kind)
        .unwrap_or_else(|| {
            kinds.push((kind, KindPlan::default()));
            kinds.len().saturating_sub(1)
        });
    kinds
        .get_mut(index)
        .map(|(_, plan)| plan)
        .ok_or_else(|| EngineError::internal("the plan of a kind is missing"))
}

fn maker_of_present(stored: Option<&StoredFact>) -> Option<JobId> {
    stored
        .filter(|stored| matches!(stored.content, StoredContent::Present(_)))
        .and_then(|stored| stored.made_by)
}

/// Letting jobs wait for a fact that they all output comes with #74. Until then, only the first of
/// them succeeds.
fn key_taken(schema: &Schema, kind: KindId, maker: JobId) -> AttemptEnding {
    let kind = schema.kind(kind).map_or("", |kind| kind.name.as_str());
    let rule = schema
        .rule(maker.rule)
        .map_or("", |rule| rule.name.as_str());
    AttemptEnding::Failed(AttemptFailure {
        kind: FailureKind::KeyTaken,
        message: format!("Another job already outputs a fact of kind '{kind}' in the result"),
        details: format!("rule '{rule}', anchor {}", maker.anchor.0),
    })
}

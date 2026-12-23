//! Decides what finishing a chunk writes. Pure: the caller reads the stored facts and writes the
//! versions.

use std::collections::HashSet;
use std::collections::hash_map::{Entry, HashMap};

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
    /// The facts that the job output before.
    previous: Vec<(KindId, StoredFact)>,
}

/// The job that outputs each fact that the plan has so far, or `None` if its job retracted it. The
/// next job is planned as if this were saved already.
type Makers = HashMap<(KindId, Vec<Fingerprint>), Option<JobId>>;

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
                previous: Vec::new(),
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

    /// The anchors of the jobs whose results replace what they output before.
    pub(crate) fn accepted_anchors(&self) -> Vec<AnchorId> {
        self.0
            .iter()
            .filter(|result| result.ending == AttemptEnding::Accepted)
            .map(|result| result.job.anchor)
            .collect()
    }

    /// Adds the facts of `kind` that the jobs of [`Self::accepted_anchors`] output before.
    pub(crate) fn add_previous(
        &mut self,
        kind: KindId,
        previous: Vec<StoredFact>,
    ) -> Result<(), EngineError> {
        let mut results: HashMap<JobId, &mut JobResult<'a>> = self
            .0
            .iter_mut()
            .filter(|result| result.ending == AttemptEnding::Accepted)
            .map(|result| (result.job, result))
            .collect();
        for fact in previous {
            if fact.content == StoredContent::Retracted {
                return Err(EngineError::internal(
                    "facts_output_by returned a retracted fact",
                ));
            }
            let result = fact
                .made_by
                .and_then(|made_by| results.get_mut(&made_by))
                .ok_or_else(|| {
                    EngineError::internal("facts_output_by returned a fact of another job")
                })?;
            result.previous.push((kind, fact));
        }
        Ok(())
    }

    /// Accepts or refuses each result as a whole.
    pub(crate) fn plan(self, schema: &Schema) -> Result<ChunkPlan<'a>, EngineError> {
        let mut plan = ChunkPlan::default();
        let mut kinds: Vec<(KindId, KindPlan<'a>)> = Vec::new();
        let mut makers = Makers::new();
        for result in self.0 {
            let attempt = result.attempt;
            let taken = result.facts.iter().find_map(|fact| {
                let planned = makers.get(&(fact.kind, fact.desired.key.clone())).copied();
                let maker = planned.unwrap_or_else(|| maker_of_present(fact.stored.as_ref()));
                maker
                    .filter(|&maker| maker != result.job)
                    .map(|maker| (fact.kind, maker))
            });
            let ending = match taken {
                Some((kind, maker)) => key_taken(schema, kind, maker),
                None => result.plan_writes(schema, &mut kinds, &mut makers)?,
            };
            plan.counts.add(&ending)?;
            plan.endings.push((attempt, ending));
        }
        plan.writes = kinds
            .into_iter()
            .map(|(kind, plan)| (kind, plan.writes))
            .filter(|(_, writes)| !writes.is_empty())
            .collect();
        Ok(plan)
    }
}

impl<'a> JobResult<'a> {
    /// Plans the facts of the result, and retracts those that the job output before and now left out.
    /// Returns what the job ends with.
    fn plan_writes(
        self,
        schema: &Schema,
        kinds: &mut Vec<(KindId, KindPlan<'a>)>,
        makers: &mut Makers,
    ) -> Result<AttemptEnding, EngineError> {
        let made_by = MadeBy {
            job: self.job,
            attempt: self.attempt,
        };
        for fact in self.facts {
            let kind = schema
                .kind(fact.kind)
                .ok_or_else(|| EngineError::internal("a result has an unknown kind"))?;
            let id = (fact.kind, fact.desired.key.clone());
            let mut stored = fact.stored;
            if let (Some(stored), Some(None)) = (&mut stored, makers.get(&id)) {
                stored.content = StoredContent::Retracted;
            }
            plan_of(kinds, fact.kind)?.add(kind, stored.as_ref(), &fact.desired)?;
            makers.insert(id, Some(self.job));
        }
        for (kind, fact) in self.previous {
            if let Entry::Vacant(left_out) = makers.entry((kind, fact.key)) {
                plan_of(kinds, kind)?.retract(fact.fact, "", Some(made_by))?;
                left_out.insert(None);
            }
        }
        Ok(self.ending)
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
/// them succeeds, even if it was orphaned since.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RuleId;
    use crate::schema::FactId;

    #[test]
    fn only_present_facts_of_accepted_jobs_can_be_retracted() -> Result<(), EngineError> {
        let job = JobId {
            rule: RuleId(0),
            anchor: AnchorId(1),
        };
        let attempt = AttemptId(2);
        let add = |ending, content| {
            let mut results = ChunkResults(vec![JobResult {
                job,
                attempt,
                ending,
                facts: Vec::new(),
                previous: Vec::new(),
            }]);
            let fact = StoredFact {
                fact: FactId(3),
                key: Vec::new(),
                content,
                made_by: Some(job),
            };
            results.add_previous(KindId(0), vec![fact])
        };
        let present = || StoredContent::Present(Vec::new());
        add(AttemptEnding::Accepted, present())?;
        for (ending, content) in [
            (AttemptEnding::Accepted, StoredContent::Retracted),
            (AttemptEnding::Rejected, present()),
            (AttemptEnding::Cancelled, present()),
        ] {
            assert!(matches!(
                add(ending, content),
                Err(EngineError::Internal(_))
            ));
        }
        Ok(())
    }
}

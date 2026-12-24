//! Decides what finishing a chunk writes. Pure: the caller reads the stored facts and writes the
//! versions.

use std::collections::HashSet;
use std::collections::hash_map::HashMap;

use crate::batch::BatchRow;
use crate::chunk::{EndedJob, Outcome};
use crate::database::{MadeBy, StoredContent, StoredFact, StoredVersion, VersionContent};
use crate::error::EngineError;
use crate::runs::{AnchorId, AttemptEnding, AttemptId, ChunkCounts, JobId};
use crate::save_plan::{PlannedWrite, check_count, key_of, values_equal};
use crate::schema::{FactId, KindId, Schema};
use crate::validation::fact_kind_of;
use crate::value::Fingerprint;

type FactKey = (KindId, Vec<Fingerprint>);

/// A fact in the result of a job.
#[derive(Debug)]
struct ResultFact<'a> {
    kind: KindId,
    key: Vec<Fingerprint>,
    row: BatchRow<'a>,
}

/// A job at the end of its chunk, with what it output before.
#[derive(Debug)]
struct JobResult<'a> {
    job: JobId,
    attempt: AttemptId,
    ending: AttemptEnding,
    facts: Vec<ResultFact<'a>>,
    previous: HashMap<FactKey, StoredFact>,
}

/// The results of a chunk.
#[derive(Debug)]
pub(crate) struct ChunkResults<'a> {
    jobs: Vec<JobResult<'a>>,
    /// The facts in the results that the job did not output before, but that are stored.
    known: HashMap<FactKey, FactId>,
}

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
        let jobs = jobs.map(|job| {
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
                    key: key_of(kind, row)?,
                    row,
                })
            });
            Ok(JobResult {
                job: job.id,
                attempt: job.attempt,
                ending,
                facts: facts.collect::<Result<_, EngineError>>()?,
                previous: HashMap::new(),
            })
        });
        Ok(Self {
            jobs: jobs.collect::<Result<_, EngineError>>()?,
            known: HashMap::new(),
        })
    }

    /// The anchors of the jobs whose results replace what they output before.
    pub(crate) fn accepted_anchors(&self) -> Vec<AnchorId> {
        self.jobs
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
            .jobs
            .iter_mut()
            .filter(|result| result.ending == AttemptEnding::Accepted)
            .map(|result| (result.job, result))
            .collect();
        for fact in previous {
            let version = fact
                .version
                .as_ref()
                .filter(|version| version.content != StoredContent::Retracted)
                .ok_or_else(|| {
                    EngineError::internal("facts_output_by returned a fact without content")
                })?;
            let result = version
                .made_by
                .and_then(|made_by| results.get_mut(&made_by))
                .ok_or_else(|| {
                    EngineError::internal("facts_output_by returned a fact of another job")
                })?;
            result.previous.insert((kind, fact.key.clone()), fact);
        }
        Ok(())
    }

    /// The keys of the facts of `kind` that their jobs did not output before, in the order that
    /// [`Self::set_known`] expects. Call it after [`Self::add_previous`].
    pub(crate) fn new_keys(&self, kind: KindId) -> Vec<&[Fingerprint]> {
        self.jobs
            .iter()
            .flat_map(|result| result.facts.iter().map(move |fact| (result, fact)))
            .filter(|(result, fact)| {
                fact.kind == kind && !result.previous.contains_key(&(kind, fact.key.clone()))
            })
            .map(|(_, fact)| fact.key.as_slice())
            .collect()
    }

    /// Sets which fact has each of [`Self::new_keys`].
    pub(crate) fn set_known(
        &mut self,
        kind: KindId,
        facts: &[Option<FactId>],
    ) -> Result<(), EngineError> {
        let keys = self.new_keys(kind);
        check_count(facts, keys.len())?;
        let known: Vec<(FactKey, FactId)> = keys
            .into_iter()
            .zip(facts)
            .filter_map(|(key, fact)| fact.map(|fact| ((kind, key.to_vec()), fact)))
            .collect();
        self.known.extend(known);
        Ok(())
    }

    /// Plans what each result changes in the output of its own job. Several jobs can output the same
    /// fact, and which of them counts is worked out on read.
    pub(crate) fn plan(self, schema: &Schema) -> Result<ChunkPlan<'a>, EngineError> {
        let mut plan = ChunkPlan::default();
        for result in self.jobs {
            plan.counts.add(&result.ending)?;
            plan.endings.push((result.attempt, result.ending.clone()));
            for (kind, write) in result.plan_writes(schema, &self.known)? {
                match plan.writes.iter_mut().find(|(other, _)| *other == kind) {
                    Some((_, writes)) => writes.push(write),
                    None => plan.writes.push((kind, vec![write])),
                }
            }
        }
        Ok(plan)
    }
}

impl<'a> JobResult<'a> {
    /// Plans the facts of the result, and retracts those that the job output before and now left out.
    fn plan_writes(
        mut self,
        schema: &Schema,
        known: &HashMap<FactKey, FactId>,
    ) -> Result<Vec<(KindId, PlannedWrite<'a>)>, EngineError> {
        let made_by = Some(MadeBy {
            job: self.job,
            attempt: self.attempt,
        });
        let mut writes = Vec::new();
        for fact in self.facts {
            let kind = schema
                .kind(fact.kind)
                .ok_or_else(|| EngineError::internal("a result has an unknown kind"))?;
            let id = (fact.kind, fact.key);
            let previous = self.previous.remove(&id);
            let version = previous.as_ref().and_then(|fact| fact.version.as_ref());
            if let Some(StoredContent::Present(values)) = version.map(|version| &version.content)
                && values_equal(kind, values, fact.row)?
            {
                continue;
            }
            let write = PlannedWrite {
                fact: previous
                    .as_ref()
                    .map(|previous| previous.fact)
                    .or_else(|| known.get(&id).copied()),
                key: id.1,
                content: VersionContent::Values(fact.row),
                note: "",
                made_by,
                joined: version.and_then(StoredVersion::number_to_keep),
                jobs_version: None,
            };
            writes.push((fact.kind, write));
        }

        let mut left_out: Vec<(FactKey, StoredFact)> = self.previous.into_iter().collect();
        left_out.sort_unstable_by_key(|(_, fact)| fact.fact.0);
        writes.extend(left_out.into_iter().map(|((kind, key), fact)| {
            let write = PlannedWrite {
                fact: Some(fact.fact),
                key,
                content: VersionContent::Retraction(None),
                note: "",
                made_by,
                joined: fact
                    .version
                    .as_ref()
                    .and_then(StoredVersion::number_to_keep),
                jobs_version: None,
            };
            (kind, write)
        }));
        Ok(writes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RuleId;
    use crate::schema::SaveNumber;

    #[test]
    fn only_present_facts_of_accepted_jobs_can_be_retracted() -> Result<(), EngineError> {
        let job = JobId {
            rule: RuleId(0),
            anchor: AnchorId(1),
        };
        let attempt = AttemptId(2);
        let add = |ending, content| {
            let mut results = ChunkResults {
                jobs: vec![JobResult {
                    job,
                    attempt,
                    ending,
                    facts: Vec::new(),
                    previous: HashMap::new(),
                }],
                known: HashMap::new(),
            };
            let fact = StoredFact {
                fact: FactId(3),
                key: Vec::new(),
                version: Some(StoredVersion {
                    content,
                    made_by: Some(job),
                    joined: SaveNumber(1),
                    jobs_version: None,
                }),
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

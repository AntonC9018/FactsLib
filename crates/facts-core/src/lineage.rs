//! Everything that a fact was made from.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::AtomicBool;

use crate::batch::{BatchRow, FactBatch, ValueError};
use crate::database::{Database, MadeBy};
use crate::engine::{Engine, check_cancelled, in_read_transaction};
use crate::error::EngineError;
use crate::history::read_observations;
use crate::lookup::Comparison;
use crate::reading::unique;
use crate::rows::{JobReference, RowPosition, ToRead};
use crate::rules::InputId;
use crate::running::require_rule;
use crate::runs::{AttemptId, JobId, Observation, Observed};
use crate::save_plan::{check_count, key_of};
use crate::schema::{KindId, PartitionId, Schema, VersionId, is_same_schema};
use crate::validation::{fact_kind_of, validate_key_rows};

/// A fact with all jobs and facts that it was made from.
#[derive(Debug)]
pub struct Lineage {
    /// The first is the one that was asked for. A fact can be there in several versions.
    pub facts: Vec<LineageFact>,
    /// Each comes after the jobs that output what it read.
    pub jobs: Vec<LineageJob>,
    /// The values of `facts`.
    pub values: Vec<(KindId, FactBatch)>,
    /// The keys of the anchor facts of `jobs`.
    pub keys: Vec<(KindId, FactBatch)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineageFact {
    /// Where it is in [`Lineage::values`].
    pub row: RowPosition,
    /// Whether the user entered it, although rules output its kind.
    pub is_manual: bool,
    /// Which of [`Lineage::jobs`] output it, or `None` if it was recorded or entered.
    pub job: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineageJob {
    /// Its key is in [`Lineage::keys`].
    pub job: JobReference,
    /// The attempt that output the facts. A later one with the same result does not replace it.
    pub attempt: AttemptId,
    /// One for each input of the rule.
    pub reads: Vec<LineageRead>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineageRead {
    pub input: InputId,
    /// Which of [`Lineage::facts`] were read. Empty if the lookup found nothing.
    pub facts: Vec<usize>,
}

impl<D: Database> Engine<D> {
    /// Returns what the current version of the fact with this key was made from, or `None` if there is no such
    /// fact now. Its jobs may have read old versions, if something changed since.
    pub fn lineage(
        &mut self,
        partition: PartitionId,
        key: &FactBatch,
        cancelled: &AtomicBool,
    ) -> Result<Option<Lineage>, EngineError> {
        self.require_ready()?;
        check_cancelled(cancelled)?;
        if !is_same_schema(key.schema(), &self.schema) {
            return Err(ValueError::new("key schema does not match engine schema").into());
        }
        if key.len() != 1 {
            return Err(ValueError::new("a lineage needs exactly one key").into());
        }
        validate_key_rows(key)?;
        let key = BatchRow { batch: key, row: 0 };
        let schema = &self.schema;
        in_read_transaction(&mut self.database, |database| {
            let Some(start) = find_start(database, partition, key)? else {
                return Ok(None);
            };
            let mut graph = Graph::default();
            graph.add(start);
            graph.follow(database, schema, partition, cancelled)?;
            graph
                .resolve(database, schema, partition, cancelled)
                .map(Some)
        })
    }
}

/// A version of a fact.
type Version = (KindId, VersionId);

/// Finds the current version of the fact with this key.
fn find_start<D: Database>(
    database: &mut D,
    partition: PartitionId,
    key: BatchRow<'_>,
) -> Result<Option<Version>, EngineError> {
    let (kind_id, kind) = fact_kind_of(key)?;
    let conditions: Vec<_> = kind
        .key_properties()
        .map(|(id, _)| (id, Comparison::Equal))
        .collect();
    let values = key_of(kind, key)?.into_iter().map(Some).collect();
    let found = database.find_matches(partition, kind_id, &conditions, &[values])?;
    check_count(&found, 1)?;
    match found.first().map(Vec::as_slice) {
        Some([]) => Ok(None),
        Some([start]) => Ok(Some((kind_id, start.version))),
        Some(_) | None => Err(EngineError::internal(
            "several current facts have the same key",
        )),
    }
}

/// The versions and attempts found so far, by their ids.
#[derive(Debug, Default)]
struct Graph {
    versions: Vec<Version>,
    places: HashMap<Version, usize>,
    /// Without the versions that no job output.
    made_by: HashMap<Version, AttemptId>,
    jobs: HashMap<AttemptId, (JobId, Vec<Observation>)>,
}

impl Graph {
    fn add(&mut self, version: Version) {
        let next = self.versions.len();
        if *self.places.entry(version).or_insert(next) == next {
            self.versions.push(version);
        }
    }

    /// Adds all that the versions were made from.
    fn follow<D: Database>(
        &mut self,
        database: &mut D,
        schema: &Schema,
        partition: PartitionId,
        cancelled: &AtomicBool,
    ) -> Result<(), EngineError> {
        let mut followed = 0;
        while let Some(added) = self.versions.get(followed..).filter(|it| !it.is_empty()) {
            check_cancelled(cancelled)?;
            let makers = find_makers(database, partition, added, cancelled)?;
            followed = self.versions.len();
            let attempts = makers
                .iter()
                .map(|(_, maker)| *maker)
                .filter(|maker| !self.jobs.contains_key(&maker.attempt));
            let attempts = unique(attempts.map(|maker| (maker.job, maker.attempt)));
            self.made_by.extend(
                makers
                    .into_iter()
                    .map(|(version, maker)| (version, maker.attempt)),
            );
            let mut observed = read_observations(
                database,
                attempts.iter().map(|(job, attempt)| (job.rule, *attempt)),
                cancelled,
            )?;
            for (job, attempt) in attempts {
                let rule = require_rule(schema, job.rule)?;
                let mut observed = observed.remove(&attempt).ok_or_else(|| {
                    EngineError::internal("an attempt was not read, or is of several jobs")
                })?;
                // The order in which queries return facts.
                observed.sort_by_key(fact_of);
                for observation in &observed {
                    if let Some(version) = version_of(observation) {
                        let input = rule.input(observation.input);
                        let input = input.ok_or_else(|| {
                            EngineError::internal("an attempt read an unknown input")
                        })?;
                        self.add((input.kind, version));
                    }
                }
                self.jobs.insert(attempt, (job, observed));
            }
        }
        Ok(())
    }

    /// Reads the facts, and numbers the jobs.
    fn resolve<D: Database>(
        mut self,
        database: &mut D,
        schema: &Schema,
        partition: PartitionId,
        cancelled: &AtomicBool,
    ) -> Result<Lineage, EngineError> {
        // An attempt only reads what was output before it started.
        let mut attempts: Vec<AttemptId> = self.jobs.keys().copied().collect();
        attempts.sort_unstable();
        let job_places: HashMap<AttemptId, usize> = attempts.iter().copied().zip(0..).collect();

        let mut values = ToRead::default();
        let facts = self
            .versions
            .iter()
            .map(|version| {
                let attempt = self.made_by.get(version);
                let job = attempt.map(|attempt| {
                    let place = job_places.get(attempt).copied();
                    place.ok_or_else(|| EngineError::internal("the job of a version is missing"))
                });
                Ok(LineageFact {
                    row: values.add(version.0, version.1),
                    is_manual: attempt.is_none() && schema.maker_of(version.0).is_some(),
                    job: job.transpose()?,
                })
            })
            .collect::<Result<_, EngineError>>()?;
        let mut keys = ToRead::default();
        let mut jobs = Vec::with_capacity(attempts.len());
        for attempt in attempts {
            let (job, observed) = self
                .jobs
                .remove(&attempt)
                .ok_or_else(|| EngineError::internal("an attempt of a lineage is missing"))?;
            let rule = require_rule(schema, job.rule)?;
            let reads = rule.inputs_with_ids().map(|(input, declared)| {
                let of_input = observed
                    .iter()
                    .filter(|observation| observation.input == input);
                let facts = of_input.filter_map(version_of).map(|version| {
                    let place = self.places.get(&(declared.kind, version)).copied();
                    place.ok_or_else(|| EngineError::internal("a fact of a lineage is missing"))
                });
                Ok(LineageRead {
                    input,
                    facts: facts.collect::<Result<_, EngineError>>()?,
                })
            });
            jobs.push(LineageJob {
                reads: reads.collect::<Result<_, EngineError>>()?,
                job: keys.add_job(schema, job)?,
                attempt,
            });
        }
        Ok(Lineage {
            facts,
            jobs,
            values: values.read_versions(database, partition, cancelled)?,
            keys: keys.read_keys(database, partition, cancelled)?,
        })
    }
}

/// Returns which attempts output these versions. Leaves out those that no job output.
fn find_makers<D: Database>(
    database: &mut D,
    partition: PartitionId,
    versions: &[Version],
    cancelled: &AtomicBool,
) -> Result<Vec<(Version, MadeBy)>, EngineError> {
    // Sorted, so that a lineage always lists the same facts in the same order.
    let mut by_kind: BTreeMap<KindId, Vec<VersionId>> = BTreeMap::new();
    for (kind, version) in versions {
        by_kind.entry(*kind).or_default().push(*version);
    }
    let mut found = Vec::new();
    for (kind, versions) in by_kind {
        check_cancelled(cancelled)?;
        let makers = database.makers(partition, kind, &versions)?;
        check_count(&makers, versions.len())?;
        let made = versions.into_iter().zip(makers);
        found.extend(made.filter_map(|(version, maker)| Some(((kind, version), maker?))));
    }
    Ok(found)
}

fn fact_of(observation: &Observation) -> Option<i64> {
    match observation.outcome {
        Observed::Found { fact, .. } => Some(fact.0),
        Observed::Nothing | Observed::Several => None,
    }
}

fn version_of(observation: &Observation) -> Option<VersionId> {
    match observation.outcome {
        Observed::Found { version, .. } => Some(version),
        Observed::Nothing | Observed::Several => None,
    }
}

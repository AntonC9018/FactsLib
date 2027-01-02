//! Closures: the jobs that are reachable from some facts in one direction.
//!
//! Both directions follow what each job would read now, and what its latest attempt read. What an
//! attempt read can be older than the latest result of the job that output it, and that job can be
//! orphaned. So its attempts that output what was read count too.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::batch::{FactBatch, ValueError};
use crate::database::{Database, MadeBy, WhichJobs};
use crate::engine::check_cancelled;
use crate::error::EngineError;
use crate::history::read_observations;
use crate::job_queries::Detail;
use crate::lineage::{Version, find_makers};
use crate::lookup::Comparison;
use crate::reading::unique;
use crate::rules::{Rule, RuleId};
use crate::running::{compared_jobs, require_rule};
use crate::runs::{AnchorId, AttemptId, ComparedJob, JobId, Observation, Observed};
use crate::save_plan::key_of;
use crate::schema::{FactId, KindId, PartitionId, Schema, VersionId, is_same_schema};
use crate::validation::{fact_kind_of, rows_of, validate_key_rows};
use crate::value::Fingerprint;

/// Everything that is reachable from some facts in one direction.
#[derive(Debug, Clone, Copy)]
pub struct Closure<'a> {
    /// The facts where it starts. Those that never existed are ignored.
    pub start_keys: &'a FactBatch,
    pub direction: Direction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// What is made from the facts.
    Downstream,
    /// What the facts were made from.
    Upstream,
}

/// Keys of facts, by their kinds.
type Keys = BTreeMap<KindId, Vec<Vec<Fingerprint>>>;

/// A version of a fact that an attempt read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ReadVersion {
    fact: FactId,
    version: Version,
}

/// Where facts are read from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place<'a> {
    pub(crate) schema: &'a Arc<Schema>,
    pub(crate) partition: PartitionId,
}

impl Closure<'_> {
    /// Returns the starting keys, each once.
    fn keys(&self, schema: &Arc<Schema>) -> Result<Keys, EngineError> {
        if !is_same_schema(self.start_keys.schema(), schema) {
            return Err(ValueError::new("key schema does not match engine schema").into());
        }
        validate_key_rows(self.start_keys)?;
        let mut keys = Keys::new();
        for row in rows_of(self.start_keys) {
            let (id, kind) = fact_kind_of(row)?;
            keys.entry(id).or_default().push(key_of(kind, row)?);
        }
        for keys in keys.values_mut() {
            *keys = unique(keys.drain(..));
        }
        Ok(keys)
    }
}

/// Finds the jobs that are downstream of some facts, from the first rule to the last.
#[derive(Debug)]
pub(crate) struct Downstream {
    start: HashSet<FactId>,
    /// Every job that was added, and whether it is in the closure.
    jobs: HashMap<JobId, bool>,
    /// Whether an attempt read something of the closure. Only has those that were asked for.
    attempts: HashMap<AttemptId, bool>,
}

impl Downstream {
    pub(crate) fn new<D: Database>(
        database: &mut D,
        place: Place<'_>,
        closure: &Closure<'_>,
    ) -> Result<Self, EngineError> {
        let mut start = HashSet::new();
        for (kind, keys) in closure.keys(place.schema)? {
            let keys: Vec<&[Fingerprint]> = keys.iter().map(Vec::as_slice).collect();
            let found = database.find_facts(place.partition, kind, &keys)?;
            start.extend(found.into_iter().flatten());
        }
        Ok(Self {
            start,
            jobs: HashMap::new(),
            attempts: HashMap::new(),
        })
    }

    /// Adds all jobs of `rule`. Those of all rules that it depends on must have been added before.
    pub(crate) fn add<D: Database>(
        &mut self,
        database: &mut D,
        place: Place<'_>,
        (id, rule): (RuleId, &Rule),
        jobs: &[ComparedJob],
    ) -> Result<(), EngineError> {
        let mut read_before = Vec::with_capacity(jobs.len());
        for job in jobs {
            read_before.push(versions_read_before(rule, job)?);
        }
        let versions = read_before.iter().flatten().copied();
        let reached = self.reached(database, place, versions)?;
        for (job, read_before) in jobs.iter().zip(read_before) {
            let is_reached = job.reading.facts().any(|found| {
                self.start.contains(&found.fact)
                    || found.made_by.is_some_and(|made_by| self.contains(made_by))
            }) || read_before.iter().any(|read| reached.contains(read));
            self.jobs.insert(job.id(id), is_reached);
        }
        Ok(())
    }

    pub(crate) fn contains(&self, job: JobId) -> bool {
        self.jobs.get(&job).copied().unwrap_or_default()
    }

    /// Returns those of `versions` that are of a starting fact, or that were made from one.
    fn reached<D: Database>(
        &mut self,
        database: &mut D,
        place: Place<'_>,
        versions: impl Iterator<Item = ReadVersion>,
    ) -> Result<HashSet<ReadVersion>, EngineError> {
        let (reached, others): (Vec<_>, Vec<_>) = unique(versions)
            .into_iter()
            .partition(|read| self.start.contains(&read.fact));
        let mut reached: HashSet<ReadVersion> = reached.into_iter().collect();
        if others.is_empty() {
            return Ok(reached);
        }
        let asked: Vec<Version> = others.iter().map(|read| read.version).collect();
        let makers: HashMap<Version, MadeBy> = find_makers(database, place.partition, &asked)?
            .into_iter()
            .collect();
        let to_follow = makers.values().filter(|maker| {
            !self.contains(maker.job) && !self.attempts.contains_key(&maker.attempt)
        });
        let to_follow: Vec<MadeBy> = to_follow.copied().collect();
        if !to_follow.is_empty() {
            self.follow_attempts(database, place, &to_follow)?;
        }
        reached.extend(others.into_iter().filter(|read| {
            makers.get(&read.version).is_some_and(|maker| {
                let is_reached = self.attempts.get(&maker.attempt).copied();
                self.contains(maker.job) || is_reached.unwrap_or_default()
            })
        }));
        Ok(reached)
    }

    /// Remembers which of these attempts read something that is reached.
    fn follow_attempts<D: Database>(
        &mut self,
        database: &mut D,
        place: Place<'_>,
        attempts: &[MadeBy],
    ) -> Result<(), EngineError> {
        let read = versions_read_by(database, place.schema, attempts)?;
        // An attempt only read what older ones had output, so this ends.
        let reached = self.reached(database, place, read.values().flatten().copied())?;
        for (attempt, read) in read {
            let is_reached = read.iter().any(|read| reached.contains(read));
            self.attempts.insert(attempt, is_reached);
        }
        Ok(())
    }
}

/// Returns the jobs of `target` that are upstream of the starting facts of `closure`.
pub(crate) fn upstream_jobs<D: Database>(
    database: &mut D,
    place: Place<'_>,
    closure: &Closure<'_>,
    target: RuleId,
    cancelled: &AtomicBool,
) -> Result<HashSet<JobId>, EngineError> {
    let keys = closure.keys(place.schema)?;
    let rules = place.schema.rules_for(keys.keys().copied().collect())?;
    if !rules.contains(&target) {
        return Ok(HashSet::new());
    }
    let mut upstream = Upstream::default();
    for (kind, keys) in keys {
        let conditions: Vec<_> = place
            .schema
            .require_kind(kind)?
            .key_properties()
            .map(|(id, _)| (id, Comparison::Equal))
            .collect();
        let searches: Vec<Vec<_>> = keys
            .into_iter()
            .map(|key| key.into_iter().map(Some).collect())
            .collect();
        let found = database.find_matches(place.partition, kind, &conditions, &searches)?;
        for made_by in found
            .into_iter()
            .flatten()
            .filter_map(|found| found.made_by)
        {
            upstream.add(made_by, None);
        }
    }
    // A job is complete once all rules that depend on its rule were followed.
    for id in rules.into_iter().rev().take_while(|id| *id != target) {
        check_cancelled(cancelled)?;
        upstream.follow(database, place, id)?;
    }
    Ok(upstream.jobs_of(target).collect())
}

/// The jobs that are upstream of some facts, with the attempts that output what was read of them.
#[derive(Debug, Default)]
struct Upstream(HashMap<JobId, HashSet<AttemptId>>);

impl Upstream {
    fn add(&mut self, job: JobId, attempt: Option<AttemptId>) {
        self.0.entry(job).or_default().extend(attempt);
    }

    fn jobs_of(&self, rule: RuleId) -> impl Iterator<Item = JobId> {
        self.0.keys().copied().filter(move |job| job.rule == rule)
    }

    /// Adds the jobs that output what the jobs of a rule read.
    fn follow<D: Database>(
        &mut self,
        database: &mut D,
        place: Place<'_>,
        id: RuleId,
    ) -> Result<(), EngineError> {
        let anchors: Vec<AnchorId> = self.jobs_of(id).map(|job| job.anchor).collect();
        if anchors.is_empty() {
            return Ok(());
        }
        let rule = require_rule(place.schema, id)?;
        let jobs = compared_jobs(
            database,
            place.schema,
            place.partition,
            (id, rule),
            WhichJobs::Of(&anchors),
            Detail::Summary,
        )?;
        let mut read = Vec::new();
        let mut orphaned: HashSet<AnchorId> = anchors.into_iter().collect();
        for job in &jobs {
            orphaned.remove(&job.stored.anchor);
            read.extend(versions_read_before(rule, job)?);
            for made_by in job.reading.facts().filter_map(|found| found.made_by) {
                self.add(made_by, None);
            }
        }
        let attempts: Vec<MadeBy> = orphaned
            .into_iter()
            .map(|anchor| JobId { rule: id, anchor })
            .flat_map(|job| {
                let attempts = self.0.get(&job).into_iter().flatten();
                attempts.map(move |&attempt| MadeBy { job, attempt })
            })
            .collect();
        let of_orphaned = versions_read_by(database, place.schema, &attempts)?;
        read.extend(of_orphaned.into_values().flatten());

        let versions = unique(read.into_iter().map(|read| read.version));
        for (_, maker) in find_makers(database, place.partition, &versions)? {
            self.add(maker.job, Some(maker.attempt));
        }
        Ok(())
    }
}

/// Returns what the latest attempt read and the job would not read now in the same version.
fn versions_read_before(rule: &Rule, job: &ComparedJob) -> Result<Vec<ReadVersion>, EngineError> {
    let Some(attempt) = &job.stored.latest_attempt else {
        return Ok(Vec::new());
    };
    let now: HashSet<(FactId, VersionId)> = job
        .reading
        .facts()
        .map(|found| (found.fact, found.version))
        .collect();
    let mut read = versions_of(rule, &attempt.observed)?;
    read.retain(|read| !now.contains(&(read.fact, read.version.1)));
    Ok(read)
}

/// Returns what each of these attempts read.
fn versions_read_by<D: Database>(
    database: &mut D,
    schema: &Schema,
    attempts: &[MadeBy],
) -> Result<HashMap<AttemptId, Vec<ReadVersion>>, EngineError> {
    let rules: HashMap<AttemptId, RuleId> = attempts
        .iter()
        .map(|made_by| (made_by.attempt, made_by.job.rule))
        .collect();
    let observed = read_observations(
        database,
        rules.iter().map(|(attempt, rule)| (*rule, *attempt)),
    )?;
    observed
        .into_iter()
        .map(|(attempt, observed)| {
            let rule = rules
                .get(&attempt)
                .ok_or_else(|| EngineError::internal("an attempt was read but not asked for"))?;
            let rule = require_rule(schema, *rule)?;
            Ok((attempt, versions_of(rule, &observed)?))
        })
        .collect()
}

fn versions_of(rule: &Rule, observed: &[Observation]) -> Result<Vec<ReadVersion>, EngineError> {
    let mut read = Vec::new();
    for observation in observed {
        if let Observed::Found { fact, version, .. } = observation.outcome {
            let input = rule
                .input(observation.input)
                .ok_or_else(|| EngineError::internal("an attempt read an unknown input"))?;
            read.push(ReadVersion {
                fact,
                version: (input.kind, version),
            });
        }
    }
    Ok(read)
}

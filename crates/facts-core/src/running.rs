//! Running: opening a run, claiming its jobs and saving their results.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::batch::ValueError;
use crate::blocking::{BlockingJobs, Unsettled};
use crate::chunk::{Chunk, Job};
use crate::chunk_plan::ChunkResults;
use crate::closures::{Closure, Direction, Downstream, upstream_jobs};
use crate::database::{Database, NewAttempt, NewAttempts, WhichJobs};
use crate::engine::{Engine, check_cancelled, in_read_transaction, in_transaction};
use crate::error::EngineError;
use crate::files::delete_attempts;
use crate::job_queries::Detail;
use crate::opening::require_files_id;
use crate::reading::{Place, Reader};
use crate::rules::{Rule, RuleId};
use crate::run_lock::{OpenRuns, take_run_lock};
use crate::runs::{
    AnchorId, AttemptEnding, AttemptFailure, AttemptId, ChunkCounts, ComparedJob, FailedJobs,
    FailureKind, JobCounts, JobState, RunEnding, RunId, facts_to_compare,
};
use crate::schema::{PartitionId, Schema, is_same_schema};
use crate::value::Timestamp;
use crate::version_writer::VersionWriter;

/// The jobs of a rule that must run, as they were when the frontier was opened.
#[derive(Debug)]
pub struct Frontier {
    run: RunId,
    partition: PartitionId,
    rule: RuleId,
    /// The jobs that were not looked at since, last one first.
    waiting: Vec<AnchorId>,
    counts: JobCounts,
    failed_jobs: FailedJobs,
}

/// Which jobs of a rule a frontier has.
#[derive(Debug, Clone, Copy)]
pub struct FrontierOptions<'a> {
    /// Leaves out all jobs outside it, also from the counts. They can still block those in it.
    pub closure: Option<Closure<'a>>,
    /// What blocks a job, besides what its rule declares.
    pub blocked_by: BlockingJobs,
    pub failed_jobs: FailedJobs,
}

impl Default for FrontierOptions<'_> {
    fn default() -> Self {
        Self {
            closure: None,
            blocked_by: BlockingJobs::OF_CURRENT_FACTS,
            failed_jobs: FailedJobs::default(),
        }
    }
}

impl Frontier {
    /// Returns the rule whose jobs these are.
    #[must_use]
    pub fn rule(&self) -> RuleId {
        self.rule
    }

    /// Returns how many jobs were in each state when the frontier was opened.
    #[must_use]
    pub fn counts(&self) -> JobCounts {
        self.counts
    }

    /// Whether there are no more jobs to claim.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }
}

impl<D: Database> Engine<D> {
    /// Starts a run in `partition`. It must have no open run, except one whose process died. That one is
    /// saved as interrupted.
    pub fn start_run(
        &mut self,
        partition: PartitionId,
        at: Timestamp,
    ) -> Result<RunId, EngineError> {
        self.require_ready()?;
        let engine_folder = self.database.engine_folder();
        let open_runs = &self.open_runs;
        let (run, lock, stopped) = in_transaction(&mut self.database, |database| {
            let open = database.find_open_run(partition)?;
            let lock = take_run_lock(engine_folder.as_deref(), partition, open, open_runs)?;
            if let Some(dead) = open {
                end_open_attempts(database, dead, &AttemptEnding::Interrupted, None)?;
                database.end_run(dead, RunEnding::Interrupted, None)?;
            }
            let stopped = database.stopped_attempts(partition)?;
            let run = RunId(database.take_ids(1)?);
            database.insert_run(run, partition, at)?;
            Ok((run, lock, stopped))
        })?;
        // Nobody looks at what they left behind, unlike the files of jobs that failed.
        delete_attempts(self.require_ready()?, &stopped);
        self.open_runs.insert(run, lock);
        Ok(run)
    }

    /// Ends a run that reached the end of its work, even if jobs failed. Its last chunk must have been
    /// finished.
    pub fn finish_run(&mut self, run: RunId, at: Timestamp) -> Result<(), EngineError> {
        self.require_ready()?;
        let open_runs = &self.open_runs;
        in_transaction(&mut self.database, |database| {
            require_no_open_chunk(database, open_runs, run)?;
            Ok(database.end_run(run, RunEnding::Finished, Some(at))?)
        })?;
        self.open_runs.remove(&run);
        Ok(())
    }

    /// Ends a run early, and cancels the jobs of a chunk that is still open. If this cannot be saved,
    /// the run is given up anyway, and the next one saves it as interrupted.
    pub fn cancel_run(&mut self, run: RunId, at: Timestamp) -> Result<(), EngineError> {
        self.require_ready()?;
        let open_runs = &self.open_runs;
        let cancelled = in_transaction(&mut self.database, |database| {
            require_open_run(database, open_runs, run)?;
            end_open_attempts(database, run, &AttemptEnding::Cancelled, Some(at))?;
            Ok(database.end_run(run, RunEnding::Cancelled, Some(at))?)
        });
        self.open_runs.remove(&run);
        cancelled
    }

    /// Finds the jobs of `rule` that must run. The last chunk of the run must have been finished.
    pub fn frontier(
        &mut self,
        run: RunId,
        rule: RuleId,
        options: &FrontierOptions<'_>,
        cancelled: &AtomicBool,
    ) -> Result<Frontier, EngineError> {
        self.require_ready()?;
        let schema = &self.schema;
        let open_runs = &self.open_runs;
        in_read_transaction(&mut self.database, |database| {
            let partition = require_no_open_chunk(database, open_runs, run)?;
            let declared = require_rule(schema, rule)?;

            let mut reader = Reader {
                database,
                schema,
                partition,
                rule: declared,
                detail: Detail::Summary,
                cancelled,
            };
            let jobs = reader.compared_jobs(rule, WhichJobs::All)?;
            let place = Place { schema, partition };
            let mut downstream = None;
            let mut upstream = None;
            match &options.closure {
                Some(closure) if closure.direction == Direction::Downstream => {
                    downstream = Some(Downstream::new(database, place, closure, cancelled)?);
                }
                Some(closure) => {
                    upstream = Some(upstream_jobs(database, place, closure, rule, cancelled)?);
                }
                None => {}
            }
            // What is above a job matters only if the job can run otherwise. Damage there is reported by
            // the frontiers of the rules that read it.
            let can_run = |job: &ComparedJob| job.can_run(run, declared, options.failed_jobs);
            let unsettled = if downstream.is_some() || jobs.iter().any(can_run) {
                let read = declared.inputs.iter().map(|input| input.kind).collect();
                let above = schema.rules_for(read)?;
                unsettled_jobs(database, place, &above, downstream.as_mut(), cancelled)?
            } else {
                Unsettled::default()
            };
            if let Some(downstream) = &mut downstream {
                downstream.add(database, place, (rule, declared), &jobs)?;
            }
            let is_in_closure = |job: &ComparedJob| {
                let id = job.id(rule);
                downstream.as_ref().is_none_or(|jobs| jobs.contains(id))
                    && upstream.as_ref().is_none_or(|jobs| jobs.contains(&id))
            };

            let mut counts = JobCounts::default();
            let mut waiting = Vec::new();
            check_cancelled(cancelled)?;
            for job in jobs.into_iter().filter(is_in_closure) {
                let state = unsettled.state_of(run, declared, &job, options);
                counts.add(state)?;
                // Claiming saves why those that found several facts fail.
                if matches!(state, JobState::ToRun | JobState::SeveralFound) {
                    waiting.push(job.stored.anchor);
                }
            }
            waiting.reverse();
            Ok(Frontier {
                run,
                partition,
                rule,
                waiting,
                counts,
                failed_jobs: options.failed_jobs,
            })
        })
    }

    /// Claims the next jobs, at most `max_jobs`, and saves an attempt for each. Leaves out those that
    /// no longer must run. Those with a lookup that finds several facts fail at once and are left out
    /// too. Returns `None` if there are no more.
    pub fn claim(
        &mut self,
        frontier: &mut Frontier,
        max_jobs: u32,
        at: Timestamp,
        cancelled: &AtomicBool,
    ) -> Result<Option<Chunk>, EngineError> {
        self.require_ready()?;
        if max_jobs == 0 {
            return Err(ValueError::new("max_jobs must be greater than zero").into());
        }
        let max_jobs = usize::try_from(max_jobs).unwrap_or(usize::MAX);
        let schema = &self.schema;
        let rule = require_rule(schema, frontier.rule)?;
        let run = frontier.run;
        let shuffle_seed = self.shuffle_seed;

        let open_runs = &self.open_runs;
        let (chunk, left) = in_transaction(&mut self.database, |database| {
            require_no_open_chunk(database, open_runs, run)?;
            let mut reader = Reader {
                database,
                schema,
                partition: frontier.partition,
                rule,
                detail: Detail::Summary,
                cancelled,
            };
            let mut left = frontier.waiting.len();
            while left > 0 {
                check_cancelled(cancelled)?;
                let start = left.saturating_sub(max_jobs);
                let anchors: Vec<AnchorId> = frontier
                    .waiting
                    .get(start..left)
                    .unwrap_or_default()
                    .iter()
                    .rev()
                    .copied()
                    .collect();
                left = start;
                let mut jobs = reader.compared_jobs(frontier.rule, WhichJobs::Of(&anchors))?;
                jobs.retain(|job| job.can_run(run, rule, frontier.failed_jobs));
                if !jobs.is_empty() {
                    let chunk = save_claim(&mut reader, frontier, &jobs, at, shuffle_seed)?;
                    check_cancelled(cancelled)?;
                    if chunk.is_some() {
                        return Ok((chunk, left));
                    }
                }
            }
            Ok((None, left))
        })?;
        frontier.waiting.truncate(left);
        Ok(chunk)
    }

    /// Saves everything that was reported about the jobs of `chunk`, except the results of jobs that
    /// would now read something else than they did. Those without a report are
    /// cancelled if `cancelled`, and fail otherwise. If this fails, the chunk stays open.
    pub fn finish_chunk(
        &mut self,
        chunk: &mut Chunk,
        cancelled: bool,
        at: Timestamp,
    ) -> Result<ChunkCounts, EngineError> {
        self.require_ready()?;
        chunk.require_open()?;
        if !is_same_schema(chunk.schema(), &self.schema) {
            return Err(ValueError::new("chunk schema does not match engine schema").into());
        }
        let rule = chunk.rule()?;
        let open_runs = &self.open_runs;
        let counts = in_transaction(&mut self.database, |database| {
            require_open_run(database, open_runs, chunk.run)?;
            if let Some(files) = chunk.files.values().next() {
                require_files_id(database, files.files_folder())?;
            }
            // Nothing stops this, so that a cancelled chunk still saves the results it has.
            let never = AtomicBool::new(false);
            let mut reader = Reader {
                database,
                schema: chunk.schema(),
                partition: chunk.partition,
                rule,
                detail: Detail::Summary,
                cancelled: &never,
            };
            let changed = changed_jobs(&mut reader, chunk)?;
            let mut results = ChunkResults::new(chunk.ended_jobs(cancelled), &changed)?;
            for output in &rule.outputs {
                let previous = database.facts_output_by(
                    chunk.partition,
                    output.kind,
                    chunk.rule_id(),
                    &results.accepted_anchors(),
                )?;
                results.add_previous(output.kind, previous)?;
                let known = database.find_facts(
                    chunk.partition,
                    output.kind,
                    &results.new_keys(output.kind),
                )?;
                results.set_known(output.kind, &known)?;
            }
            let plan = results.plan(chunk.schema())?;
            let mut writer = VersionWriter::new(database, chunk.partition, at, &never);
            for (kind, writes) in plan.writes {
                writer.write(kind, writes)?;
            }
            database.end_attempts(&plan.endings, Some(at))?;
            Ok(plan.counts)
        })?;
        chunk.end();
        Ok(counts)
    }
}

/// Finds the unsettled jobs of `rules`, which must have all rules that they depend on, each after those.
/// Adds all their jobs to `downstream`.
pub(crate) fn unsettled_jobs<D: Database>(
    database: &mut D,
    place: Place<'_>,
    rules: &[RuleId],
    mut downstream: Option<&mut Downstream<'_>>,
    cancelled: &AtomicBool,
) -> Result<Unsettled, EngineError> {
    let mut unsettled = Unsettled::default();
    for &id in rules {
        check_cancelled(cancelled)?;
        let rule = require_rule(place.schema, id)?;
        let mut reader = Reader {
            database,
            schema: place.schema,
            partition: place.partition,
            rule,
            detail: Detail::Summary,
            cancelled,
        };
        let jobs = reader.compared_jobs(id, WhichJobs::All)?;
        unsettled.add(id, rule, &jobs);
        if let Some(downstream) = &mut downstream {
            downstream.add(database, place, (id, rule), &jobs)?;
        }
    }
    Ok(unsettled)
}

impl<D: Database> Reader<'_, D> {
    /// Reads jobs of the rule, which has this id, and compares them to their latest attempts.
    pub(crate) fn compared_jobs(
        &mut self,
        rule: RuleId,
        which: WhichJobs<'_>,
    ) -> Result<Vec<ComparedJob>, EngineError> {
        check_cancelled(self.cancelled)?;
        let stored = self.database.jobs(self.partition, rule, which)?;
        let readings = self.read(&stored)?;
        let to_compare = stored.iter().zip(&readings).flat_map(|(job, reading)| {
            reading.inputs().flat_map(|(input, now)| {
                facts_to_compare(&job.observed(input), now)
                    .into_iter()
                    .map(move |fact| (input, fact))
            })
        });
        let projections = self.projections(to_compare)?;
        Ok(stored
            .into_iter()
            .zip(readings)
            .map(|(job, reading)| {
                ComparedJob::new(job, reading, |input, fact| projections.get(input, fact))
            })
            .collect())
    }
}

/// Returns the jobs of `chunk` that would now read something else than they did, or that no longer
/// exist because their anchor facts are no longer current.
fn changed_jobs<D: Database>(
    reader: &mut Reader<'_, D>,
    chunk: &Chunk,
) -> Result<HashSet<AnchorId>, EngineError> {
    let anchors: Vec<AnchorId> = chunk.jobs().iter().map(|job| job.anchor).collect();
    let jobs = reader.compared_jobs(chunk.rule_id(), WhichJobs::Of(&anchors))?;
    let mut changed: HashSet<AnchorId> = anchors.into_iter().collect();
    for job in jobs.iter().filter(|job| !job.has_changed()) {
        changed.remove(&job.stored.anchor);
    }
    Ok(changed)
}

/// Saves an attempt for each of `jobs`. Those with a lookup that finds several facts fail at once.
/// Returns the others with what they read, or `None` if there are none.
fn save_claim<D: Database>(
    reader: &mut Reader<'_, D>,
    frontier: &Frontier,
    jobs: &[ComparedJob],
    at: Timestamp,
    shuffle_seed: Option<u64>,
) -> Result<Option<Chunk>, EngineError> {
    let count = u32::try_from(jobs.len())
        .map_err(|err| EngineError::internal(format!("too many jobs in a chunk: {err}")))?;
    let found = jobs.iter().flat_map(|job| job.reading.found());
    let projections = reader.projections(found)?;
    let first_id = reader.database.take_ids(count)?;
    let attempts = (first_id..)
        .zip(jobs)
        .map(|(id, job)| {
            Ok(NewAttempt {
                attempt: AttemptId(id),
                anchor: job.stored.anchor,
                observed: job.reading.observations(&projections)?,
                searches: job.reading.searches.clone(),
            })
        })
        .collect::<Result<Vec<_>, EngineError>>()?;
    reader.database.insert_attempts(&NewAttempts {
        run: frontier.run,
        rule: frontier.rule,
        implementation_version: reader.rule.implementation_version,
        started_at: at,
        attempts: &attempts,
    })?;

    let mut claimed = Vec::new();
    let mut readings = Vec::new();
    let mut failed = Vec::new();
    for (attempt, job) in attempts.iter().zip(jobs) {
        if let Some((input, matches)) = job.reading.several() {
            let failure = AttemptFailure {
                kind: FailureKind::SeveralFound,
                message: reader.describe_several(input, matches)?,
                details: String::new(),
            };
            failed.push((attempt.attempt, AttemptEnding::Failed(failure)));
        } else {
            claimed.push(Job {
                attempt: attempt.attempt,
                anchor: attempt.anchor,
            });
            readings.push(&job.reading);
        }
    }
    reader.database.end_attempts(&failed, Some(at))?;
    if claimed.is_empty() {
        return Ok(None);
    }

    let inputs = reader
        .rule
        .inputs_with_ids()
        .map(|(input, _)| reader.facts(input, &readings, shuffle_seed))
        .collect::<Result<_, _>>()?;
    Ok(Some(Chunk::new(
        frontier.run,
        frontier.partition,
        frontier.rule,
        claimed,
        inputs,
        reader.schema,
    )))
}

fn end_open_attempts<D: Database>(
    database: &mut D,
    run: RunId,
    ending: &AttemptEnding,
    at: Option<Timestamp>,
) -> Result<(), EngineError> {
    let open: Vec<_> = database
        .open_attempts(run)?
        .into_iter()
        .map(|attempt| (attempt, ending.clone()))
        .collect();
    Ok(database.end_attempts(&open, at)?)
}

/// Returns the partition of `run`, which must be open in this engine.
fn require_open_run<D: Database>(
    database: &mut D,
    open_runs: &OpenRuns,
    run: RunId,
) -> Result<PartitionId, EngineError> {
    let found = database
        .find_run(run)?
        .ok_or_else(|| ValueError::new(format!("there is no run {}", run.0)))?;
    if found.ending.is_some() {
        return Err(EngineError::out_of_order(format!(
            "run {} has already ended",
            run.0
        )));
    }
    // Another engine may have it open, or this one gave it up because it could not be cancelled.
    if !open_runs.contains_key(&run) {
        return Err(EngineError::out_of_order(format!(
            "this engine does not have run {} open",
            run.0
        )));
    }
    Ok(found.partition)
}

/// Returns the partition of `run`, which must be open and have no open chunk.
fn require_no_open_chunk<D: Database>(
    database: &mut D,
    open_runs: &OpenRuns,
    run: RunId,
) -> Result<PartitionId, EngineError> {
    let partition = require_open_run(database, open_runs, run)?;
    if !database.open_attempts(run)?.is_empty() {
        return Err(open_chunk(run));
    }
    Ok(partition)
}

pub(crate) fn require_rule(schema: &Schema, id: RuleId) -> Result<&Rule, ValueError> {
    schema
        .rule(id)
        .ok_or_else(|| ValueError::new(format!("unknown rule id: {}", id.0)))
}

fn open_chunk(run: RunId) -> EngineError {
    EngineError::out_of_order(format!("run {} still has an open chunk", run.0))
}

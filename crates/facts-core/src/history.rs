//! The attempts and runs that were saved.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use crate::batch::FactBatch;
use crate::database::{AttemptEntry, AttemptsOf, Database, PageRequest, RunPage};
use crate::engine::{Engine, check_cancelled, in_read_transaction};
use crate::error::EngineError;
use crate::input_changes::{InputChange, VersionChange, changes_between, have_changed};
use crate::job_queries::{Detail, check_job_filter};
use crate::reading::unique;
use crate::rows::{JobReference, ToRead};
use crate::rules::{ImplementationVersion, RuleId};
use crate::running::require_rule;
use crate::runs::{AttemptEnding, AttemptId, Observation, RunId, StaleReasons};
use crate::save_plan::check_count;
use crate::schema::{KindId, PartitionId};
use crate::value::Timestamp;

#[derive(Debug, Clone, Copy)]
pub struct AttemptQuery<'a> {
    pub of: AttemptsOf<'a>,
    pub detail: Detail,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptRecord {
    pub attempt: AttemptId,
    pub run: RunId,
    /// Its key is in [`AttemptPage::keys`].
    pub job: JobReference,
    /// That of the rule when the attempt started.
    pub implementation_version: ImplementationVersion,
    pub started_at: Timestamp,
    /// `None` while it runs, or if nobody knows when it was interrupted.
    pub ended_at: Option<Timestamp>,
    /// `None` while it runs. The details of a failure are only there with [`Detail::Full`].
    pub ending: Option<AttemptEnding>,
    /// Why the job had to run, compared with the attempt before. None without [`Detail::Full`].
    pub reasons: StaleReasons,
    /// What it read and the attempt before did not, in [`AttemptPage::facts`]. Empty without
    /// [`Detail::Full`], and for the first attempt.
    pub changes: Vec<InputChange>,
}

/// One page of attempts, the newest first.
#[derive(Debug)]
pub struct AttemptPage {
    pub attempts: Vec<AttemptRecord>,
    /// The old and new versions of what changed.
    pub facts: Vec<(KindId, FactBatch)>,
    /// The anchor facts of the jobs, with only their keys.
    pub keys: Vec<(KindId, FactBatch)>,
    pub next_after: Option<AttemptId>,
}

impl<D: Database> Engine<D> {
    /// Reads one page of attempts, also of jobs that no longer exist. A run that is not in `partition` has
    /// none.
    pub fn attempts(
        &mut self,
        partition: PartitionId,
        query: &AttemptQuery<'_>,
        page: &PageRequest<'_, AttemptId>,
    ) -> Result<AttemptPage, EngineError> {
        self.check_page(page.max_rows, page.cancelled)?;
        if let AttemptsOf::Rule { rule, filter } = query.of {
            check_job_filter(&self.schema, rule, filter)?;
        }
        let schema = &self.schema;
        in_read_transaction(&mut self.database, |database| {
            let stored = database.attempts(partition, query.of, page)?;
            let causes = match query.detail {
                Detail::Summary => vec![Cause::default(); stored.attempts.len()],
                Detail::Full => causes_of(database, &stored.attempts, page.cancelled)?,
            };
            let mut facts = ToRead::default();
            let mut keys = ToRead::default();
            let attempts = stored.attempts.into_iter().zip(causes);
            let attempts = attempts
                .map(|(attempt, cause)| {
                    let rule = require_rule(schema, attempt.job.rule)?;
                    let changes = cause.changes.into_iter();
                    Ok(AttemptRecord {
                        attempt: attempt.attempt,
                        run: attempt.run,
                        job: keys.add_job(schema, attempt.job)?,
                        implementation_version: attempt.implementation_version,
                        started_at: attempt.started_at,
                        ended_at: attempt.ended_at,
                        ending: attempt
                            .ending
                            .map(|ending| ending.with_detail(query.detail)),
                        reasons: cause.reasons,
                        changes: changes
                            .map(|change| change.resolve(rule, &mut facts))
                            .collect::<Result<_, _>>()?,
                    })
                })
                .collect::<Result<_, EngineError>>()?;
            Ok(AttemptPage {
                attempts,
                facts: facts.read_versions(database, partition, page.cancelled)?,
                keys: keys.read_keys(database, partition, page.cancelled)?,
                next_after: stored.next_after,
            })
        })
    }

    /// Reads one page of the runs of `partition`.
    pub fn runs(
        &mut self,
        partition: PartitionId,
        page: &PageRequest<'_, RunId>,
    ) -> Result<RunPage, EngineError> {
        self.check_page(page.max_rows, page.cancelled)?;
        Ok(self.database.runs(partition, page)?)
    }
}

/// Why the job of an attempt had to run.
#[derive(Debug, Clone, Default)]
struct Cause {
    reasons: StaleReasons,
    changes: Vec<VersionChange>,
}

/// Compares each attempt with the one before it of the same job.
fn causes_of<D: Database>(
    database: &mut D,
    attempts: &[AttemptEntry],
    cancelled: &AtomicBool,
) -> Result<Vec<Cause>, EngineError> {
    let ids: Vec<AttemptId> = attempts.iter().map(|attempt| attempt.attempt).collect();
    check_cancelled(cancelled)?;
    let before = database.before_attempts(&ids)?;
    check_count(&before, ids.len())?;
    let compared = attempts.iter().zip(&before).flat_map(|(attempt, before)| {
        let previous = before.latest_attempt.map(|previous| previous.attempt);
        let compared = previous.into_iter().chain([attempt.attempt]);
        compared.map(|id| (attempt.job.rule, id))
    });
    let observed = read_observations(database, compared, cancelled)?;
    let observed_by = |id: AttemptId| {
        let observed = observed.get(&id).map(Vec::as_slice);
        observed.ok_or_else(|| EngineError::internal("an attempt was not read"))
    };
    attempts
        .iter()
        .zip(before)
        .map(|(attempt, before)| {
            let Some(previous) = before.latest_attempt else {
                return Ok(Cause {
                    reasons: StaleReasons {
                        never_ran: true,
                        rerun_requested: before.is_rerun_requested,
                        ..StaleReasons::default()
                    },
                    changes: Vec::new(),
                });
            };
            let read_before = observed_by(previous.attempt)?;
            let read = observed_by(attempt.attempt)?;
            Ok(Cause {
                reasons: StaleReasons {
                    never_ran: false,
                    inputs_changed: have_changed(read_before, read),
                    implementation_version_changed: previous.implementation_version
                        != attempt.implementation_version,
                    latest_attempt_not_accepted: !previous.is_accepted,
                    rerun_requested: before.is_rerun_requested,
                },
                changes: changes_between(read_before, read),
            })
        })
        .collect()
}

/// Returns what each of the attempts read. Each is given with its rule.
pub(crate) fn read_observations<D: Database>(
    database: &mut D,
    attempts: impl Iterator<Item = (RuleId, AttemptId)>,
    cancelled: &AtomicBool,
) -> Result<HashMap<AttemptId, Vec<Observation>>, EngineError> {
    let mut by_rule: HashMap<RuleId, Vec<AttemptId>> = HashMap::new();
    for (rule, attempt) in unique(attempts) {
        by_rule.entry(rule).or_default().push(attempt);
    }
    let mut observed = HashMap::new();
    for (rule, attempts) in by_rule {
        check_cancelled(cancelled)?;
        let of_rule = database.observations(rule, &attempts)?;
        check_count(&of_rule, attempts.len())?;
        observed.extend(attempts.into_iter().zip(of_rule));
    }
    Ok(observed)
}

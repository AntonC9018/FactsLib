//! Runs, jobs and attempts, and which jobs must run.

use std::collections::HashSet;

use crate::error::EngineError;
use crate::rules::{Rule, RuleId};
use crate::schema::{FactId, PartitionId, VersionId};
use crate::value::Hash;

/// Identifies a run in a database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RunId(pub i64);

/// Identifies one try of a job in a database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AttemptId(pub i64);

/// Identifies a job within its rule: the id of its anchor fact, or of its partition if the rule has
/// no anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AnchorId(pub i64);

/// Identifies a job in a database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct JobId {
    pub rule: RuleId,
    pub anchor: AnchorId,
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnding {
    /// The host reached the end of its work, even if jobs failed.
    Finished,
    /// The host left it early.
    Cancelled,
    /// Its process died, as a later run found.
    Interrupted,
}

/// A run read back from storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredRun {
    pub partition: PartitionId,
    /// `None` while the run is open.
    pub ending: Option<RunEnding>,
}

/// Why an attempt failed. Only the engine decides this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// The host reported it.
    Host,
    /// The host reported neither a result nor a failure.
    NoResult,
}

/// What is saved about a failed attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptFailure {
    pub kind: FailureKind,
    pub message: String,
    pub details: String,
}

/// How an attempt ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttemptEnding {
    /// The result counts, and the job is up to date.
    Accepted,
    /// What the job read changed while it ran, so its result does not count.
    Rejected,
    Failed(AttemptFailure),
    /// The chunk ended before the job had a result.
    Cancelled,
    /// The process died before the chunk ended, so nothing says how the job went.
    Interrupted,
}

/// What an attempt read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observation {
    pub version: VersionId,
    /// The [`hash_projection`](crate::hash_projection) of that version.
    pub projection: Hash,
}

/// The latest attempt of a job, read back from storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredAttempt {
    pub attempt: AttemptId,
    pub run: RunId,
    pub implementation_version: u32,
    /// What it read of the anchor fact, or `None` if the rule has no anchor.
    pub observed: Option<Observation>,
    /// Whether it ended as [`AttemptEnding::Accepted`].
    pub accepted: bool,
}

/// A job read back from storage. It exists as long as its anchor fact is current.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredJob {
    pub anchor: AnchorId,
    /// The current version of the anchor fact, or `None` if the rule has no anchor.
    pub anchor_version: Option<VersionId>,
    /// The job that output the current version of the anchor fact, if one did.
    pub anchor_made_by: Option<JobId>,
    /// The run in which it did.
    pub anchor_made_in: Option<RunId>,
    pub latest_attempt: Option<StoredAttempt>,
    /// The latest rerun request that no later attempt answered by being accepted.
    pub rerun_request: Option<RerunRequest>,
}

/// A saved request to run a job again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RerunRequest {
    /// The latest attempt when it was saved. Only later ones can answer the request.
    pub after: Option<AttemptId>,
}

/// How many jobs of a rule are in each state when a frontier is opened.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JobCounts {
    /// Can be claimed.
    pub to_run: u32,
    /// Something they read has a new version from this run, but nothing that they depend on changed.
    pub unchanged: u32,
    /// Must run, but so must a job above.
    pub blocked: u32,
    /// Were tried in this run already, without an accepted result, and nothing that they depend on
    /// changed since.
    pub failed_before: u32,
    pub up_to_date: u32,
}

/// How many jobs of a chunk ended in each way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChunkCounts {
    pub accepted: u32,
    /// What they depend on changed while they ran, so they are still stale.
    pub rejected: u32,
    pub failed: u32,
    pub cancelled: u32,
}

impl JobCounts {
    pub(crate) fn add(&mut self, state: JobState) -> Result<(), EngineError> {
        increment(match state {
            JobState::ToRun => &mut self.to_run,
            JobState::Blocked => &mut self.blocked,
            JobState::TriedInRun => &mut self.failed_before,
            JobState::Unchanged => &mut self.unchanged,
            JobState::UpToDate => &mut self.up_to_date,
        })
    }
}

impl ChunkCounts {
    pub(crate) fn add(&mut self, ending: &AttemptEnding) -> Result<(), EngineError> {
        increment(match ending {
            AttemptEnding::Accepted => &mut self.accepted,
            AttemptEnding::Rejected => &mut self.rejected,
            AttemptEnding::Failed(_) => &mut self.failed,
            AttemptEnding::Cancelled => &mut self.cancelled,
            AttemptEnding::Interrupted => {
                return Err(EngineError::internal("a chunk ended as interrupted"));
            }
        })
    }
}

fn increment(count: &mut u32) -> Result<(), EngineError> {
    *count = count
        .checked_add(1)
        .ok_or_else(|| EngineError::internal("too many jobs to count"))?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JobState {
    ToRun,
    Blocked,
    TriedInRun,
    Unchanged,
    UpToDate,
}

/// What a job would read now, compared to what its latest attempt read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Comparison {
    SameVersion,
    /// A new version that is the same in what the job depends on.
    SameProjection,
    Changed,
}

/// A job that was compared to its latest attempt.
#[derive(Debug)]
pub(crate) struct ComparedJob {
    pub(crate) stored: StoredJob,
    comparison: Comparison,
}

impl StoredJob {
    /// Returns the fact whose projection [`ComparedJob::new`] needs. Most jobs have none, because
    /// they read the current version already.
    pub(crate) fn fact_to_compare(&self) -> Option<FactId> {
        let observed = self.latest_attempt?.observed?;
        self.anchor_fact()
            .filter(|_| self.anchor_version != Some(observed.version))
    }

    pub(crate) fn anchor_fact(&self) -> Option<FactId> {
        self.anchor_version.map(|_version| FactId(self.anchor.0))
    }
}

impl ComparedJob {
    /// `current` is the projection of [`StoredJob::fact_to_compare`].
    pub(crate) fn new(stored: StoredJob, current: Option<Hash>) -> Self {
        let observed = stored.latest_attempt.and_then(|attempt| attempt.observed);
        let comparison = if observed.map(|observed| observed.version) == stored.anchor_version {
            Comparison::SameVersion
        } else if current.is_some() && observed.map(|observed| observed.projection) == current {
            Comparison::SameProjection
        } else {
            Comparison::Changed
        };
        Self { stored, comparison }
    }

    /// Whether the latest attempt read something else than the job would read now.
    pub(crate) fn has_changed(&self) -> bool {
        self.comparison == Comparison::Changed
    }

    /// Whether the job can still be claimed, apart from what is above it.
    pub(crate) fn can_run(&self, run: RunId, rule: &Rule) -> bool {
        self.is_stale(rule) && !self.was_tried_in(run, rule)
    }

    fn is_stale(&self, rule: &Rule) -> bool {
        self.stored.rerun_request.is_some()
            || self
                .stored
                .latest_attempt
                .is_none_or(|attempt| !attempt.accepted || self.is_outdated(attempt, rule))
    }

    /// Each run tries a job once, unless something changed since. An accepted result does not count.
    fn was_tried_in(&self, run: RunId, rule: &Rule) -> bool {
        self.stored.latest_attempt.is_some_and(|attempt| {
            attempt.run == run && !attempt.accepted && !self.is_outdated(attempt, rule)
        })
    }

    fn is_outdated(&self, attempt: StoredAttempt, rule: &Rule) -> bool {
        attempt.implementation_version != rule.implementation_version
            || self.has_changed()
            || self.was_rerun_requested_after(attempt)
    }

    fn was_rerun_requested_after(&self, attempt: StoredAttempt) -> bool {
        self.stored
            .rerun_request
            .is_some_and(|request| request.after == Some(attempt.attempt))
    }

    fn is_unchanged_in(&self, run: RunId) -> bool {
        self.comparison == Comparison::SameProjection && self.stored.anchor_made_in == Some(run)
    }
}

/// The jobs whose results may still change, because they or jobs above them must run.
#[derive(Debug, Default)]
pub(crate) struct Unsettled(HashSet<JobId>);

impl Unsettled {
    /// Adds what is unsettled among `jobs` of `rule`. The jobs of all rules that `rule` depends on
    /// must have been added before.
    pub(crate) fn add(&mut self, id: RuleId, rule: &Rule, jobs: &[ComparedJob]) {
        for job in jobs {
            if job.is_stale(rule) || self.is_above(job) {
                self.0.insert(JobId {
                    rule: id,
                    anchor: job.stored.anchor,
                });
            }
        }
    }

    fn is_above(&self, job: &ComparedJob) -> bool {
        job.stored
            .anchor_made_by
            .is_some_and(|made_by| self.0.contains(&made_by))
    }

    pub(crate) fn state_of(&self, run: RunId, rule: &Rule, job: &ComparedJob) -> JobState {
        if !job.is_stale(rule) {
            if job.is_unchanged_in(run) {
                JobState::Unchanged
            } else {
                JobState::UpToDate
            }
        } else if job.was_tried_in(run, rule) {
            JobState::TriedInRun
        } else if self.is_above(job) {
            JobState::Blocked
        } else {
            JobState::ToRun
        }
    }
}

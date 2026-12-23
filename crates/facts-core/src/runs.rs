//! Runs, jobs and attempts, and which jobs must run.

use std::collections::HashSet;

use crate::error::EngineError;
use crate::rules::{Rule, RuleId};
use crate::schema::{PartitionId, VersionId};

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
    Cancelled,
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
    /// The result has a fact that another job already outputs.
    KeyTaken,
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
    Failed(AttemptFailure),
    /// The chunk ended before the job had a result.
    Cancelled,
}

/// The latest attempt of a job, read back from storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredAttempt {
    pub run: RunId,
    pub implementation_version: u32,
    /// The version of the anchor fact that it read, or `None` if the rule has no anchor.
    pub anchor_version: Option<VersionId>,
    /// Whether it ended as [`AttemptEnding::Accepted`].
    pub accepted: bool,
}

/// A job read back from storage. It exists as long as its anchor fact has a current version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredJob {
    pub anchor: AnchorId,
    /// The current version of the anchor fact, or `None` if the rule has no anchor.
    pub anchor_version: Option<VersionId>,
    /// The job that output the current version of the anchor fact, if one did.
    pub anchor_made_by: Option<JobId>,
    pub latest_attempt: Option<StoredAttempt>,
}

/// How many jobs of a rule are in each state when a frontier is opened.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JobCounts {
    /// Can be claimed.
    pub to_run: u32,
    /// Something they read has a new version from this run, but not in what they depend on. None yet:
    /// each job depends on its whole anchor fact.
    pub unchanged: u32,
    /// Must run, but so must a job above.
    pub blocked: u32,
    /// Were tried in this run already, without an accepted result.
    pub failed_before: u32,
    pub up_to_date: u32,
}

/// How many jobs of a chunk ended in each way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChunkCounts {
    pub accepted: u32,
    /// What they read changed while they ran. None yet: such a job is accepted and stays stale.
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
            JobState::UpToDate => &mut self.up_to_date,
        })
    }
}

impl ChunkCounts {
    pub(crate) fn add(&mut self, ending: &AttemptEnding) -> Result<(), EngineError> {
        increment(match ending {
            AttemptEnding::Accepted => &mut self.accepted,
            AttemptEnding::Failed(_) => &mut self.failed,
            AttemptEnding::Cancelled => &mut self.cancelled,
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
    UpToDate,
}

/// The jobs whose results may still change, because they or jobs above them must run.
#[derive(Debug, Default)]
pub(crate) struct Unsettled(HashSet<JobId>);

impl Unsettled {
    /// Adds what is unsettled among `jobs` of `rule`. The jobs of all rules that `rule` depends on
    /// must have been added before.
    pub(crate) fn add(&mut self, id: RuleId, rule: &Rule, jobs: &[StoredJob]) {
        for job in jobs {
            if is_stale(rule, job) || self.is_above(job) {
                self.0.insert(JobId {
                    rule: id,
                    anchor: job.anchor,
                });
            }
        }
    }

    fn is_above(&self, job: &StoredJob) -> bool {
        job.anchor_made_by
            .is_some_and(|made_by| self.0.contains(&made_by))
    }

    pub(crate) fn state_of(&self, run: RunId, rule: &Rule, job: &StoredJob) -> JobState {
        if !is_stale(rule, job) {
            JobState::UpToDate
        } else if was_tried_in(run, job) {
            JobState::TriedInRun
        } else if self.is_above(job) {
            JobState::Blocked
        } else {
            JobState::ToRun
        }
    }
}

/// Whether the job can still be claimed, apart from what is above it.
pub(crate) fn can_run(run: RunId, rule: &Rule, job: &StoredJob) -> bool {
    is_stale(rule, job) && !was_tried_in(run, job)
}

/// Whether the job must run. Any new version of the anchor fact counts as a change.
fn is_stale(rule: &Rule, job: &StoredJob) -> bool {
    job.latest_attempt.is_none_or(|attempt| {
        !attempt.accepted
            || attempt.implementation_version != rule.implementation_version
            || attempt.anchor_version != job.anchor_version
    })
}

/// Each run tries a job once. An accepted result does not count, because the anchor fact can change
/// after it.
fn was_tried_in(run: RunId, job: &StoredJob) -> bool {
    job.latest_attempt
        .is_some_and(|attempt| attempt.run == run && !attempt.accepted)
}

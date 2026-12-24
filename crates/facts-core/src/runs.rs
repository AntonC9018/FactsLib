//! Runs, jobs and attempts, and which jobs must run.

use std::collections::HashSet;

use crate::error::EngineError;
use crate::reading::{JobReading, Reading};
use crate::rules::{InputId, Rule, RuleId};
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
    /// A lookup found several facts, so the host was not asked.
    SeveralFound,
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

/// What an attempt read for one input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observation {
    pub input: InputId,
    pub outcome: Observed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observed {
    /// No fact matched.
    Nothing,
    Found {
        fact: FactId,
        version: VersionId,
        /// The [`hash_projection`](crate::hash_projection) of that version.
        projection: Hash,
    },
    /// Several facts matched, and no pick decided between them.
    Several,
}

/// A current fact that a job reads, or could.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredMatch {
    pub fact: FactId,
    pub version: VersionId,
    /// The job that output the version, if one did.
    pub made_by: Option<JobId>,
    /// The run in which it did.
    pub made_in: Option<RunId>,
}

/// The latest attempt of a job, read back from storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAttempt {
    pub attempt: AttemptId,
    pub run: RunId,
    pub implementation_version: u32,
    /// What it read. A lookup that was not searched has none.
    pub observed: Vec<Observation>,
    /// Whether it ended as [`AttemptEnding::Accepted`].
    pub accepted: bool,
}

/// A job read back from storage. It exists as long as its anchor fact is current.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredJob {
    pub anchor: AnchorId,
    /// The anchor fact, or `None` if the rule has no anchor.
    pub anchor_fact: Option<StoredMatch>,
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
    /// Must run, but so must a job above, or a required lookup finds nothing.
    pub blocked: u32,
    /// Must run, but a lookup finds several facts. Claiming saves a failed attempt for each.
    pub several_found: u32,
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
            JobState::SeveralFound => &mut self.several_found,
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
    SeveralFound,
    TriedInRun,
    Unchanged,
    UpToDate,
}

/// What a job would read now, compared to what its latest attempt read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Comparison {
    /// The same versions, or again nothing or several facts.
    Same,
    /// A new version of a fact that is the same in what the job depends on.
    SameProjection,
    Changed,
}

/// A job that was compared to its latest attempt.
#[derive(Debug)]
pub(crate) struct ComparedJob {
    pub(crate) stored: StoredJob,
    /// What it would read now.
    pub(crate) reading: JobReading,
    comparison: Comparison,
    /// The runs that made the versions that are new since the latest attempt.
    new_versions_from: Vec<RunId>,
}

impl StoredAttempt {
    /// Returns what the attempt read for an input, or `None` if a lookup was not searched.
    pub(crate) fn observed(&self, input: InputId) -> Option<Observed> {
        self.observed
            .iter()
            .find(|observation| observation.input == input)
            .map(|observation| observation.outcome)
    }
}

/// Returns the fact whose current projection must be compared with what an attempt read. Most reads
/// have none, because they are of the current version already.
pub(crate) fn fact_to_compare(observed: Option<Observed>, reading: &Reading) -> Option<FactId> {
    match (observed, reading) {
        (Some(Observed::Found { fact, version, .. }), Reading::Found(found))
            if fact == found.fact && version != found.version =>
        {
            Some(fact)
        }
        _ => None,
    }
}

/// `projection` is that of [`fact_to_compare`].
fn compare(observed: Option<Observed>, reading: &Reading, projection: Option<Hash>) -> Comparison {
    match (observed, reading) {
        (None, Reading::NotSearched)
        | (Some(Observed::Nothing), Reading::Nothing)
        | (Some(Observed::Several), Reading::Several(_)) => Comparison::Same,
        (
            Some(Observed::Found {
                version,
                projection: observed,
                ..
            }),
            Reading::Found(found),
        ) => {
            if version == found.version {
                Comparison::Same
            } else if projection == Some(observed) {
                Comparison::SameProjection
            } else {
                Comparison::Changed
            }
        }
        _ => Comparison::Changed,
    }
}

impl ComparedJob {
    /// `projection_of` returns the current projection of what a job reads for an input, if it is a
    /// [`fact_to_compare`].
    pub(crate) fn new(
        stored: StoredJob,
        reading: JobReading,
        projection_of: impl Fn(InputId, FactId) -> Option<Hash>,
    ) -> Self {
        let mut comparison = Comparison::Same;
        let mut new_versions_from = Vec::new();
        for (input, now) in reading.inputs() {
            let observed = stored
                .latest_attempt
                .as_ref()
                .and_then(|attempt| attempt.observed(input));
            let projection =
                fact_to_compare(observed, now).and_then(|fact| projection_of(input, fact));
            let compared = compare(observed, now, projection);
            if compared == Comparison::SameProjection
                && let Reading::Found(found) = now
            {
                new_versions_from.extend(found.made_in);
            }
            comparison = comparison.max(compared);
        }
        Self {
            stored,
            reading,
            comparison,
            new_versions_from,
        }
    }

    /// Whether the latest attempt read something else than the job would read now.
    pub(crate) fn has_changed(&self) -> bool {
        self.comparison == Comparison::Changed
    }

    /// Whether the job can still be claimed, apart from what is above it.
    pub(crate) fn can_run(&self, run: RunId, rule: &Rule) -> bool {
        self.is_stale(rule) && !self.was_tried_in(run, rule) && !self.reading.lacks_required(rule)
    }

    fn is_stale(&self, rule: &Rule) -> bool {
        // A job that ran before its rule had to wait for a fact is stale until the fact is there.
        self.stored.rerun_request.is_some()
            || self.reading.lacks_required(rule)
            || self
                .stored
                .latest_attempt
                .as_ref()
                .is_none_or(|attempt| !attempt.accepted || self.is_outdated(attempt, rule))
    }

    /// Each run tries a job once, unless something changed since. An accepted result does not count.
    fn was_tried_in(&self, run: RunId, rule: &Rule) -> bool {
        self.stored.latest_attempt.as_ref().is_some_and(|attempt| {
            attempt.run == run && !attempt.accepted && !self.is_outdated(attempt, rule)
        })
    }

    fn is_outdated(&self, attempt: &StoredAttempt, rule: &Rule) -> bool {
        attempt.implementation_version != rule.implementation_version
            || self.has_changed()
            || self.was_rerun_requested_after(attempt)
    }

    fn was_rerun_requested_after(&self, attempt: &StoredAttempt) -> bool {
        self.stored
            .rerun_request
            .is_some_and(|request| request.after == Some(attempt.attempt))
    }

    fn is_unchanged_in(&self, run: RunId) -> bool {
        self.comparison == Comparison::SameProjection && self.new_versions_from.contains(&run)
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
        job.reading
            .facts()
            .filter_map(|found| found.made_by)
            .any(|made_by| self.0.contains(&made_by))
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
        } else if self.is_above(job) || job.reading.lacks_required(rule) {
            JobState::Blocked
        } else if job.reading.several().is_some() {
            JobState::SeveralFound
        } else {
            JobState::ToRun
        }
    }
}

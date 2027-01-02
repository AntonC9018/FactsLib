//! Which unfinished jobs keep others from running.

use std::collections::HashMap;
use std::ops::{BitOr, BitOrAssign};

use crate::rules::{Rule, RuleId};
use crate::running::FrontierOptions;
use crate::runs::{ComparedJob, JobId, JobState, JobStates, RunId};
use crate::schema::KindId;

/// Unfinished jobs for which another job waits. A job is unfinished if it is stale or potentially
/// affected.
///
/// All but [`Self::OF_CURRENT_FACTS`] are about jobs that could add a fact of a kind that is searched,
/// or a fact from which a job makes one. It does not matter whether a lookup would find that fact.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BlockingJobs(u8);

impl BlockingJobs {
    pub const NONE: Self = Self(0);
    /// Those that output what the job would read now, also if they failed or lack a fact.
    pub const OF_CURRENT_FACTS: Self = Self(1);
    /// Those that can still run, now or after others.
    pub const CAN_ADD_FACTS: Self = Self(1 << 1);
    /// Those that failed, and those that wait for one that did.
    pub const FAILED: Self = Self(1 << 2);
    /// Those whose rule needs a fact that is missing, and those that wait for one of them.
    pub const MISSING_FACT: Self = Self(1 << 3);

    /// Whether these have all of `others`.
    #[must_use]
    pub fn contains(self, others: Self) -> bool {
        self.0 & others.0 == others.0
    }

    fn intersects(self, others: Self) -> bool {
        self.0 & others.0 != 0
    }

    /// Returns those of these that cannot run until something changes.
    fn stuck(self) -> Self {
        Self(self.0 & (Self::FAILED.0 | Self::MISSING_FACT.0))
    }
}

impl BitOr for BlockingJobs {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for BlockingJobs {
    fn bitor_assign(&mut self, other: Self) {
        *self = *self | other;
    }
}

/// The jobs whose results may still change, because they or jobs above them must run.
#[derive(Debug, Default)]
pub(crate) struct Unsettled {
    /// As what each of them blocks a job that waits for more facts.
    jobs: HashMap<JobId, BlockingJobs>,
    /// The same for all that could lead to a fact of a kind.
    leading_to: HashMap<KindId, BlockingJobs>,
}

impl Unsettled {
    /// Adds what is unsettled among `jobs` of `rule`. The jobs of all rules that `rule` depends on
    /// must have been added before.
    pub(crate) fn add(&mut self, id: RuleId, rule: &Rule, jobs: &[ComparedJob]) {
        let mut leading_here = BlockingJobs::NONE;
        for input in &rule.inputs {
            leading_here |= self.leading_to(input.kind);
        }
        for job in jobs {
            if job.is_stale(rule) || self.is_above(job) {
                let blocks_as = self.blocks_as(rule, job);
                leading_here |= blocks_as;
                let job = JobId {
                    rule: id,
                    anchor: job.stored.anchor,
                };
                self.jobs.insert(job, blocks_as);
            }
        }
        for output in &rule.outputs {
            *self.leading_to.entry(output.kind).or_default() |= leading_here;
        }
    }

    fn leading_to(&self, kind: KindId) -> BlockingJobs {
        self.leading_to.get(&kind).copied().unwrap_or_default()
    }

    /// Returns as what an unsettled job blocks a job that waits for more facts.
    fn blocks_as(&self, rule: &Rule, job: &ComparedJob) -> BlockingJobs {
        let mut stuck = BlockingJobs::NONE;
        if job.has_failed(rule) {
            stuck |= BlockingJobs::FAILED;
        }
        if job.reading.is_blocked() {
            stuck |= BlockingJobs::MISSING_FACT;
        }
        for above in self.above(job).filter_map(|above| self.jobs.get(&above)) {
            stuck |= above.stuck();
        }
        for input in &rule.inputs {
            let leading_to = self.leading_to(input.kind);
            for jobs in [BlockingJobs::FAILED, BlockingJobs::MISSING_FACT] {
                if input.role.blocked_by().contains(jobs) && leading_to.contains(jobs) {
                    stuck |= jobs;
                }
            }
        }
        if stuck == BlockingJobs::NONE {
            BlockingJobs::CAN_ADD_FACTS
        } else {
            stuck
        }
    }

    pub(crate) fn contains(&self, job: JobId) -> bool {
        self.jobs.contains_key(&job)
    }

    /// Returns those that output what `job` would read now. One can be there several times.
    pub(crate) fn above(&self, job: &ComparedJob) -> impl Iterator<Item = JobId> {
        let made_by = job.reading.facts().filter_map(|found| found.made_by);
        made_by.filter(|made_by| self.contains(*made_by))
    }

    fn is_above(&self, job: &ComparedJob) -> bool {
        self.above(job).next().is_some()
    }

    /// Whether `job` waits for one of these, or for what its rule declares.
    fn blocks(&self, rule: &Rule, job: &ComparedJob, blocked_by: BlockingJobs) -> bool {
        rule.inputs_with_ids().any(|(id, input)| {
            let blocked_by = blocked_by | input.role.blocked_by();
            let found = job.reading.input(id).all_facts();
            let mut made_by = found.iter().filter_map(|found| found.made_by);
            let is_behind_current = blocked_by.contains(BlockingJobs::OF_CURRENT_FACTS)
                && made_by.any(|made_by| self.contains(made_by));
            // Another anchor fact would be for another job.
            let could_find_more = Some(id) != rule.anchor().map(|(anchor, _)| anchor);
            is_behind_current
                || (could_find_more && blocked_by.intersects(self.leading_to(input.kind)))
        })
    }

    pub(crate) fn states_of(&self, rule: &Rule, job: &ComparedJob) -> JobStates {
        if !job.is_stale(rule) {
            return if self.is_above(job) {
                JobStates::POTENTIALLY_AFFECTED
            } else {
                JobStates::UP_TO_DATE
            };
        }
        let mut states = JobStates::STALE;
        if job.has_failed(rule) {
            states |= JobStates::FAILED;
        }
        if job.reading.is_blocked() {
            states |= JobStates::BLOCKED_BY_MISSING_FACT;
        }
        if self.blocks(rule, job, BlockingJobs::OF_CURRENT_FACTS) {
            states |= JobStates::BLOCKED_BY_JOB_ABOVE;
        }
        states
    }

    pub(crate) fn state_of(
        &self,
        run: RunId,
        rule: &Rule,
        job: &ComparedJob,
        options: &FrontierOptions,
    ) -> JobState {
        if !job.is_stale(rule) {
            if job.is_unchanged_in(run) {
                JobState::Unchanged
            } else {
                JobState::UpToDate
            }
        } else if job.is_left_out(run, rule, options.failed_jobs) {
            JobState::FailedBefore
        } else if job.reading.is_blocked() || self.blocks(rule, job, options.blocked_by) {
            JobState::Blocked
        } else if job.reading.several().is_some() {
            JobState::SeveralFound
        } else {
            JobState::ToRun
        }
    }
}

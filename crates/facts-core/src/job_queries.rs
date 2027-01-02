//! Which state each job is in, and why.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::batch::{FactBatch, ValueError};
use crate::database::{Database, Filter, PageRequest, WhichJobs};
use crate::engine::{Engine, check_cancelled, in_read_transaction};
use crate::error::EngineError;
use crate::input_changes::{InputChange, VersionChange, changes_between};
use crate::reading::{Missing, Reader, unique};
use crate::rows::{JobReference, RowPosition, ToRead};
use crate::rules::{InputId, Rule, RuleId};
use crate::running::require_rule;
use crate::runs::{
    AttemptEnding, AttemptFailure, ComparedJob, JobId, JobStates, StaleReasons, Unsettled,
};
use crate::schema::{FactId, KindId, PartitionId, Schema, VersionId};
use crate::validation::{unknown_kind, validate_key_filter};

/// How much a query reads about each job or attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Detail {
    Summary,
    /// Also what changed, what is missing, which jobs must run first, and the details of errors.
    Full,
}

#[derive(Debug, Clone, Copy)]
pub struct JobQuery<'a> {
    /// `None` is for all rules.
    pub rule: Option<RuleId>,
    /// Finds the jobs in any of these states.
    pub states: JobStates,
    /// Can only use the key of the anchor fact, and needs a rule.
    pub filter: Option<&'a Filter>,
    pub detail: Detail,
}

/// A job as it was when the query started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobStatus {
    /// Its key is in [`JobPage::keys`].
    pub job: JobReference,
    pub states: JobStates,
    /// None if the job must only run because a fact that it needs is missing.
    pub reasons: StaleReasons,
    /// Why the latest attempt failed, if it did. The details are only there with [`Detail::Full`].
    pub failure: Option<AttemptFailure>,
    /// What the job would read now and its latest attempt did not, in [`JobPage::facts`]. Empty without
    /// [`Detail::Full`], and if the job never ran.
    pub changes: Vec<InputChange>,
    /// Empty without [`Detail::Full`].
    pub missing_inputs: Vec<MissingInput>,
    /// The jobs that output what the job would read now and that must or may run again. Empty without
    /// [`Detail::Full`].
    pub jobs_above: Vec<JobReference>,
}

/// A lookup or set that lacks something that its rule needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingInput {
    pub input: InputId,
    /// The facts of earlier sets that no fact was found for, in [`JobPage::keys`]. Empty if it is enough
    /// that nothing was found.
    pub facts_without_match: Vec<RowPosition>,
}

/// One page of jobs, by rule and then in the order of their anchor facts. A rule comes after those that
/// output what it reads.
#[derive(Debug)]
pub struct JobPage {
    pub jobs: Vec<JobStatus>,
    /// The old and new versions of what changed.
    pub facts: Vec<(KindId, FactBatch)>,
    /// Facts that have only their keys.
    pub keys: Vec<(KindId, FactBatch)>,
    pub next_after: Option<JobCursor>,
}

/// Where the next page of jobs starts. It has the jobs that were found for the first page, so the pages
/// fit together even if something changes in between.
#[derive(Debug, Clone)]
pub struct JobCursor {
    found: Arc<Vec<FoundJob>>,
    next: usize,
}

/// A [`JobStatus`] whose facts were not read yet.
#[derive(Debug)]
struct FoundJob {
    job: JobId,
    states: JobStates,
    reasons: StaleReasons,
    failure: Option<AttemptFailure>,
    changes: Vec<VersionChange>,
    missing: Vec<Missing>,
    above: Vec<JobId>,
}

impl<D: Database> Engine<D> {
    /// Reads one page of the jobs in some of the states. The first page finds the jobs of all pages.
    pub fn jobs(
        &mut self,
        partition: PartitionId,
        query: &JobQuery<'_>,
        page: &PageRequest<'_, JobCursor>,
    ) -> Result<JobPage, EngineError> {
        self.check_page(page.max_rows, page.cancelled)?;
        check_query(&self.schema, query)?;
        let schema = &self.schema;
        in_read_transaction(&mut self.database, |database| {
            let JobCursor { found, next: start } = if let Some(cursor) = &page.after {
                cursor.clone()
            } else {
                let found = find_jobs(database, schema, partition, query, page.cancelled)?;
                JobCursor {
                    found: Arc::new(found),
                    next: 0,
                }
            };
            let max_rows = usize::try_from(page.max_rows).unwrap_or(usize::MAX);
            let end = start.saturating_add(max_rows).min(found.len());

            let mut facts = ToRead::default();
            let mut keys = ToRead::default();
            let jobs = found
                .get(start..end)
                .unwrap_or_default()
                .iter()
                .map(|job| job.resolve(schema, &mut facts, &mut keys))
                .collect::<Result<_, _>>()?;
            Ok(JobPage {
                jobs,
                facts: facts.read_versions(database, partition)?,
                keys: keys.read_keys(database, partition)?,
                next_after: (end < found.len()).then_some(JobCursor { found, next: end }),
            })
        })
    }
}

fn check_query(schema: &Schema, query: &JobQuery<'_>) -> Result<(), EngineError> {
    if query.states == JobStates::default() {
        return Err(ValueError::new("a job query needs at least one state").into());
    }
    match (query.rule, query.filter) {
        (Some(rule), filter) => check_job_filter(schema, rule, filter),
        (None, None) => Ok(()),
        (None, Some(_)) => {
            Err(ValueError::new("the jobs of all rules cannot be filtered together").into())
        }
    }
}

/// Checks a filter on the keys of the jobs of a rule.
pub(crate) fn check_job_filter(
    schema: &Schema,
    rule: RuleId,
    filter: Option<&Filter>,
) -> Result<(), EngineError> {
    let declared = require_rule(schema, rule)?;
    let Some(filter) = filter else {
        return Ok(());
    };
    let Some((_, anchor)) = declared.anchor() else {
        return Err(ValueError::new(format!(
            "rule '{}' has no anchor whose key could be filtered",
            declared.name
        ))
        .into());
    };
    let kind = schema
        .kind(anchor.kind)
        .ok_or_else(|| unknown_kind(anchor.kind))?;
    Ok(validate_key_filter(kind, filter)?)
}

fn find_jobs<D: Database>(
    database: &mut D,
    schema: &Arc<Schema>,
    partition: PartitionId,
    query: &JobQuery<'_>,
    cancelled: &AtomicBool,
) -> Result<Vec<FoundJob>, EngineError> {
    let rules = match query.rule {
        Some(id) => {
            let rule = require_rule(schema, id)?;
            let read = rule.inputs.iter().map(|input| input.kind).collect();
            let mut rules = schema.rules_for(read)?;
            rules.push(id);
            rules
        }
        None => schema.rules_in_order()?,
    };
    let mut unsettled = Unsettled::default();
    let mut found = Vec::new();
    for id in rules {
        let rule = require_rule(schema, id)?;
        let is_searched = query.rule.is_none_or(|searched| searched == id);
        let which = match query.filter {
            Some(filter) if is_searched => WhichJobs::Matching(filter),
            Some(_) | None => WhichJobs::All,
        };
        let detail = if is_searched {
            query.detail
        } else {
            Detail::Summary
        };
        let mut reader = Reader {
            database,
            schema,
            partition,
            rule,
            detail,
            cancelled,
        };
        let jobs = reader.compared_jobs(id, which)?;
        unsettled.add(id, rule, &jobs);
        if !is_searched {
            continue;
        }
        let mut of_rule = Vec::new();
        for job in &jobs {
            let states = unsettled.states_of(rule, job);
            if states.intersects(query.states) {
                of_rule.push((job, states));
            }
        }
        let changes = match query.detail {
            Detail::Summary => vec![Vec::new(); of_rule.len()],
            Detail::Full => changes_of(&mut reader, of_rule.iter().map(|(job, _)| *job))?,
        };
        found.extend(
            of_rule
                .into_iter()
                .zip(changes)
                .map(|((job, states), changes)| {
                    FoundJob::new((id, rule), job, states, changes, (query.detail, &unsettled))
                }),
        );
    }
    check_cancelled(cancelled)?;
    Ok(found)
}

impl AttemptFailure {
    fn with(self, detail: Detail) -> Self {
        match detail {
            Detail::Summary => Self {
                details: String::new(),
                ..self
            },
            Detail::Full => self,
        }
    }
}

impl AttemptEnding {
    /// Leaves out the details of a failure unless they were asked for.
    pub(crate) fn with(self, detail: Detail) -> Self {
        match self {
            Self::Failed(failure) => Self::Failed(failure.clone().with(detail)),
            Self::Accepted | Self::Rejected | Self::Cancelled | Self::Interrupted => self,
        }
    }
}

/// Returns for each job what it would read now and its latest attempt did not.
fn changes_of<'a, D: Database>(
    reader: &mut Reader<'_, D>,
    jobs: impl Iterator<Item = &'a ComparedJob> + Clone,
) -> Result<Vec<Vec<VersionChange>>, EngineError> {
    let read = jobs
        .clone()
        .filter(|job| job.has_changed())
        .flat_map(|job| job.reading.found());
    let projections = reader.projections(read)?;
    jobs.map(|job| match &job.stored.latest_attempt {
        Some(attempt) if job.has_changed() => {
            let now = job.reading.observations(&projections)?;
            Ok(changes_between(&attempt.observed, &now))
        }
        Some(_) | None => Ok(Vec::new()),
    })
    .collect()
}

impl FoundJob {
    fn new(
        (id, rule): (RuleId, &Rule),
        job: &ComparedJob,
        states: JobStates,
        changes: Vec<VersionChange>,
        (detail, unsettled): (Detail, &Unsettled),
    ) -> Self {
        let (missing, above) = match detail {
            Detail::Summary => (Vec::new(), Vec::new()),
            Detail::Full => (job.reading.missing.clone(), unique(unsettled.above(job))),
        };
        Self {
            job: JobId {
                rule: id,
                anchor: job.stored.anchor,
            },
            states,
            reasons: job.reasons(rule),
            failure: job.failure().map(|failure| failure.clone().with(detail)),
            changes,
            missing,
            above,
        }
    }

    fn resolve(
        &self,
        schema: &Schema,
        facts: &mut ToRead<VersionId>,
        keys: &mut ToRead<FactId>,
    ) -> Result<JobStatus, EngineError> {
        let rule = require_rule(schema, self.job.rule)?;
        let changes = self.changes.iter();
        let missing_inputs = self.missing.iter().map(|missing| {
            let facts = missing.without_match.iter();
            MissingInput {
                input: missing.input,
                facts_without_match: facts.map(|(kind, fact)| keys.add(*kind, *fact)).collect(),
            }
        });
        Ok(JobStatus {
            states: self.states,
            reasons: self.reasons,
            failure: self.failure.clone(),
            changes: changes
                .map(|change| change.resolve(rule, facts))
                .collect::<Result<_, _>>()?,
            missing_inputs: missing_inputs.collect(),
            job: keys.add_job(schema, self.job)?,
            jobs_above: self
                .above
                .iter()
                .map(|job| keys.add_job(schema, *job))
                .collect::<Result<_, _>>()?,
        })
    }
}

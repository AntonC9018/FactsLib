//! The jobs that a host claimed, and what it reports about them.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use crate::batch::{BatchRow, FactBatch, ValueError};
use crate::error::EngineError;
use crate::files::{FilesFolder, WrittenFiles, check_written_files};
use crate::reading::InputFacts;
use crate::rules::{Cardinality, InputId, Rule, RuleId};
use crate::runs::{AnchorId, AttemptEnding, AttemptFailure, AttemptId, FailureKind, JobId, RunId};
use crate::save_plan::key_of;
use crate::schema::{PartitionId, Schema, is_same_schema};
use crate::validation::{fact_kind_of, rows_in, rows_of, validate_fact_rows};

/// A claimed job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Job {
    pub attempt: AttemptId,
    pub anchor: AnchorId,
}

/// What the host reported about a job. The first report is final.
#[derive(Debug, Clone)]
enum Report {
    /// The rows of [`Chunk::facts`] with the result.
    Completed(Range<usize>),
    Failed {
        message: String,
        details: String,
    },
}

/// Jobs that were claimed together, and are saved together by
/// [`Engine::finish_chunk`](crate::Engine::finish_chunk). It keeps what the host reports in memory.
#[derive(Debug)]
pub struct Chunk {
    pub(crate) run: RunId,
    pub(crate) partition: PartitionId,
    rule: RuleId,
    /// Sorted by their attempts.
    jobs: Vec<Job>,
    /// One for each job.
    reports: Vec<Option<Report>>,
    /// One for each input of the rule.
    inputs: Vec<InputFacts>,
    /// The facts of all results.
    facts: FactBatch,
    /// The files of the jobs that created some.
    pub(crate) files: HashMap<AttemptId, Arc<WrittenFiles>>,
    ended: bool,
}

/// A claimed job at the end of its chunk.
#[derive(Debug)]
pub(crate) struct EndedJob<'a> {
    pub(crate) id: JobId,
    pub(crate) attempt: AttemptId,
    pub(crate) outcome: Outcome<'a>,
}

#[derive(Debug)]
pub(crate) enum Outcome<'a> {
    Completed(Vec<BatchRow<'a>>),
    /// Ends without a result.
    Ended(AttemptEnding),
}

impl Chunk {
    /// `jobs` must be sorted by their attempts.
    pub(crate) fn new(
        run: RunId,
        partition: PartitionId,
        rule: RuleId,
        jobs: Vec<Job>,
        inputs: Vec<InputFacts>,
        schema: &Arc<Schema>,
    ) -> Self {
        Self {
            run,
            partition,
            rule,
            reports: vec![None; jobs.len()],
            jobs,
            facts: FactBatch::new(schema),
            inputs,
            files: HashMap::new(),
            ended: false,
        }
    }

    pub(crate) fn rule_id(&self) -> RuleId {
        self.rule
    }

    /// Returns the claimed jobs.
    #[must_use]
    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    /// Returns the facts that the jobs read for an input, each once, or `None` if the rule does not
    /// have it. They stay readable after the chunk.
    #[must_use]
    pub fn input_facts(&self, input: InputId) -> Option<&Arc<FactBatch>> {
        self.inputs.get(input.index()).map(|input| &input.facts)
    }

    /// Returns the rows of [`Self::input_facts`] that the job with this position in [`Self::jobs`]
    /// reads: one for the anchor, at most one for a lookup, any number for a set.
    #[must_use]
    pub fn input_rows(&self, job: usize, input: InputId) -> &[usize] {
        self.inputs
            .get(input.index())
            .map_or(&[], |input| input.rows_of(job))
    }

    /// Reports the whole result of a job: facts of any of the rule's output kinds.
    pub fn complete(&mut self, attempt: AttemptId, facts: &FactBatch) -> Result<(), EngineError> {
        let index = self.unreported(attempt)?;
        if !is_same_schema(facts.schema(), self.schema()) {
            return Err(ValueError::new("the facts are of another schema than the chunk").into());
        }
        validate_fact_rows(facts, None)?;
        validate_result(self.rule()?, facts)?;
        check_written_files(facts, self.files.get(&attempt).map(AsRef::as_ref))?;

        let start = self.facts.len();
        for row in rows_of(facts) {
            self.facts.add_copy(row)?;
        }
        self.set_report(index, Report::Completed(start..self.facts.len()))
    }

    /// Reports that a job failed.
    pub fn fail(
        &mut self,
        attempt: AttemptId,
        message: &str,
        details: &str,
    ) -> Result<(), EngineError> {
        let index = self.unreported(attempt)?;
        let report = Report::Failed {
            message: message.to_owned(),
            details: details.to_owned(),
        };
        self.set_report(index, report)
    }

    pub(crate) fn require_open(&self) -> Result<(), EngineError> {
        if self.ended {
            return Err(EngineError::out_of_order("the chunk has already ended"));
        }
        Ok(())
    }

    pub(crate) fn end(&mut self) {
        self.ended = true;
    }

    /// Returns how each job ended. One without a report was cancelled if `cancelled`, and failed
    /// otherwise.
    pub(crate) fn ended_jobs(&self, cancelled: bool) -> impl Iterator<Item = EndedJob<'_>> {
        self.jobs
            .iter()
            .zip(&self.reports)
            .map(move |(job, report)| EndedJob {
                id: JobId {
                    rule: self.rule,
                    anchor: job.anchor,
                },
                attempt: job.attempt,
                outcome: match report {
                    Some(Report::Completed(rows)) => {
                        Outcome::Completed(rows_in(&self.facts, rows.clone()).collect())
                    }
                    Some(Report::Failed { message, details }) => {
                        Outcome::Ended(AttemptEnding::Failed(AttemptFailure {
                            kind: FailureKind::Host,
                            message: message.clone(),
                            details: details.clone(),
                        }))
                    }
                    None if cancelled => Outcome::Ended(AttemptEnding::Cancelled),
                    None => Outcome::Ended(AttemptEnding::Failed(AttemptFailure {
                        kind: FailureKind::NoResult,
                        message: "The job reported neither a result nor a failure".to_owned(),
                        details: String::new(),
                    })),
                },
            })
    }

    pub(crate) fn schema(&self) -> &Arc<Schema> {
        self.facts.schema()
    }

    pub(crate) fn rule(&self) -> Result<&Rule, EngineError> {
        self.schema()
            .rule(self.rule)
            .ok_or_else(|| EngineError::internal("a chunk has an unknown rule"))
    }

    /// Returns the files of a job that has no report yet. `folder` is from
    /// [`Engine::prepare_files_folder`](crate::Engine::prepare_files_folder). The rest needs no engine, so
    /// other jobs can report meanwhile.
    pub fn job_files(
        &mut self,
        folder: &Arc<FilesFolder>,
        attempt: AttemptId,
    ) -> Result<Arc<WrittenFiles>, EngineError> {
        self.unreported(attempt)?;
        let files = match self.files.entry(attempt) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(WrittenFiles::of_attempt(folder, attempt)?),
        };
        Ok(Arc::clone(files))
    }

    /// Returns the position of a job that has no report yet.
    pub(crate) fn unreported(&self, attempt: AttemptId) -> Result<usize, EngineError> {
        self.require_open()?;
        let index = self
            .jobs
            .binary_search_by_key(&attempt, |job| job.attempt)
            .ok()
            .ok_or_else(|| {
                ValueError::new(format!("attempt {} is not in this chunk", attempt.0))
            })?;
        match self.reports.get(index) {
            Some(Some(_)) => Err(EngineError::out_of_order(format!(
                "attempt {} already has a result or a failure",
                attempt.0
            ))),
            Some(None) | None => Ok(index),
        }
    }

    fn set_report(&mut self, index: usize, report: Report) -> Result<(), EngineError> {
        let slot = self
            .reports
            .get_mut(index)
            .ok_or_else(|| EngineError::internal("a job has no place for its report"))?;
        *slot = Some(report);
        Ok(())
    }
}

/// Checks that `facts` are of the kinds that `rule` outputs, as many of each as it declares, and with
/// different keys.
fn validate_result(rule: &Rule, facts: &FactBatch) -> Result<(), EngineError> {
    let mut keys = HashSet::with_capacity(facts.len());
    for row in rows_of(facts) {
        let (kind_id, kind) = fact_kind_of(row)?;
        if rule.output(kind_id).is_none() {
            return Err(ValueError::new(format!(
                "rule '{}' does not output kind '{}'",
                rule.name, kind.name
            ))
            .into());
        }
        if !keys.insert((kind_id, key_of(kind, row)?)) {
            return Err(ValueError::new(format!(
                "row {} has the same key as another fact of kind '{}' in this result",
                row.row, kind.name
            ))
            .into());
        }
    }
    for output in &rule.outputs {
        let count = keys.iter().filter(|(kind, _)| *kind == output.kind).count();
        let expected = match output.cardinality {
            Cardinality::One if count != 1 => "exactly one",
            Cardinality::Optional if count > 1 => "at most one",
            Cardinality::One | Cardinality::Optional | Cardinality::Many => continue,
        };
        let kind = facts.schema().kind(output.kind);
        return Err(ValueError::new(format!(
            "a result of rule '{}' has {count} facts of kind '{}', but must have {expected}",
            rule.name,
            kind.map_or("", |kind| kind.name.as_str())
        ))
        .into());
    }
    Ok(())
}

//! Reading the jobs of a claimed chunk.

use std::mem::MaybeUninit;
use std::sync::Arc;

use facts_core::{AttemptId, Chunk, InputId, Rule, RuleId};

use crate::data::{FactsData, FactsRow, count_of, read_data};
use crate::error::{FactsErrorCode, Failure};
use crate::guard;
use crate::handles::PartitionHandle;
use crate::pages::{Listed, free, item_at};
use crate::types::{FactsAttemptId, FactsInputId};

/// The jobs that `facts_frontier_claim` returned, and what they read. Owned by the caller and freed with
/// `facts_claimed_jobs_free`. They can be read until their engine is closed, as `FactsData`, also after
/// their chunk ended.
pub struct FactsClaimedJobs(Listed<ClaimedJob, RuleId>);

struct ClaimedJob {
    attempt: AttemptId,
    /// For each input of the rule, the rows of its row set that the job reads.
    inputs: Vec<Vec<u32>>,
}

impl std::fmt::Debug for FactsClaimedJobs {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FactsClaimedJobs")
            .finish_non_exhaustive()
    }
}

impl FactsClaimedJobs {
    /// `rule` is the one whose jobs `chunk` has.
    pub(crate) fn new(
        chunk: &Chunk,
        (rule_id, rule): (RuleId, &Rule),
        partition: &PartitionHandle,
    ) -> Result<Self, Failure> {
        // Row set `i` has the facts that the jobs read for input `i`.
        let row_sets = rule
            .inputs_with_ids()
            .map(|(id, input)| {
                let facts = chunk.input_facts(id).ok_or_else(|| {
                    Failure::internal("a chunk lacks an input of its rule".to_owned())
                })?;
                Ok((input.kind, Arc::clone(facts)))
            })
            .collect::<Result<Vec<_>, Failure>>()?;
        let jobs = chunk
            .jobs()
            .iter()
            .enumerate()
            .map(|(index, job)| {
                let inputs = rule
                    .inputs_with_ids()
                    .map(|(input, _)| rows_of(chunk, index, input))
                    .collect::<Result<_, _>>()?;
                Ok(ClaimedJob {
                    attempt: job.attempt,
                    inputs,
                })
            })
            .collect::<Result<_, Failure>>()?;
        Ok(Self(Listed::new(partition, row_sets, jobs, rule_id)?))
    }

    /// Returns the rows of the row set of `input` that the job reads.
    fn input_rows(&self, job: u32, input: FactsInputId) -> Result<&[u32], Failure> {
        if self.0.more != input.rule.into() {
            return Err(Failure::invalid_argument("`input` is of another rule"));
        }
        item_at(&self.0.item(job)?.inputs, input.number).map(Vec::as_slice)
    }
}

fn rows_of(chunk: &Chunk, job: usize, input: InputId) -> Result<Vec<u32>, Failure> {
    chunk
        .input_rows(job, input)
        .iter()
        .map(|&row| {
            u32::try_from(row).map_err(|err| Failure::internal(format!("a row exceeds u32: {err}")))
        })
        .collect()
}

/// Does the work of a getter.
fn get<T>(
    jobs: Option<&FactsClaimedJobs>,
    value: Option<&mut MaybeUninit<T>>,
    null_message: &'static str,
    read: impl FnOnce(&FactsClaimedJobs) -> Result<T, Failure>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let jobs = jobs.ok_or_else(|| Failure::invalid_argument("`jobs` is NULL"))?;
        read_data(&jobs.0.facts, value, null_message, |_| read(jobs))
    })
}

/// @brief Counts the jobs that were claimed. They are numbered from 0.
/// @param jobs Jobs returned by `facts_frontier_claim`.
/// @param[out] count Receives the number of jobs.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `jobs` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_claimed_jobs_count(
    jobs: Option<&FactsClaimedJobs>,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    get(jobs, count, "`count` is NULL", |jobs| {
        count_of(&jobs.0.items)
    })
}

/// @brief Returns the facts that the jobs read. `facts_input_row` tells where those of each job are.
/// @param jobs Jobs returned by `facts_frontier_claim`.
/// @param[out] facts Receives the facts. They belong to `jobs` and are freed with them.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `jobs` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_claimed_jobs_facts(
    jobs: Option<&FactsClaimedJobs>,
    facts: Option<&mut MaybeUninit<*const FactsData>>,
) -> FactsErrorCode {
    get(jobs, facts, "`facts` is NULL", |jobs| {
        Ok(std::ptr::from_ref(&jobs.0.facts))
    })
}

/// @brief Reads the attempt of a claimed job, which `facts_complete` and `facts_fail` need.
/// @param jobs Jobs returned by `facts_frontier_claim`.
/// @param job Job number.
/// @param[out] attempt Receives the id of the attempt.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `job` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `jobs` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_job_attempt(
    jobs: Option<&FactsClaimedJobs>,
    job: u32,
    attempt: Option<&mut MaybeUninit<FactsAttemptId>>,
) -> FactsErrorCode {
    get(jobs, attempt, "`attempt` is NULL", |jobs| {
        Ok(jobs.0.item(job)?.attempt.into())
    })
}

/// @brief Counts the facts that a job reads for an input.
/// @param jobs Jobs returned by `facts_frontier_claim`.
/// @param job Job number.
/// @param input Input id.
/// @param[out] count Receives the number of facts. It is 1 for the anchor, 0 or 1 for a lookup, and
/// any number for a set lookup.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, `job` or `input` is out of range, or `input`
/// is of another rule.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `jobs` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_count(
    jobs: Option<&FactsClaimedJobs>,
    job: u32,
    input: FactsInputId,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    get(jobs, count, "`count` is NULL", |jobs| {
        count_of(jobs.input_rows(job, input)?)
    })
}

/// @brief Finds a fact that a job reads for an input, in the facts of `facts_claimed_jobs_facts`.
/// @param jobs Jobs returned by `facts_frontier_claim`.
/// @param job Job number.
/// @param input Input id.
/// @param index Which of the facts of `facts_input_count`. Those of a set lookup are in an arbitrary
/// order, unless `FactsOpenOptions.shuffle_seed` is set.
/// @param[out] row Receives where the fact is.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, `job`, `input` or `index` is out of range, or
/// `input` is of another rule.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `jobs` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_row(
    jobs: Option<&FactsClaimedJobs>,
    job: u32,
    input: FactsInputId,
    index: u32,
    row: Option<&mut MaybeUninit<FactsRow>>,
) -> FactsErrorCode {
    get(jobs, row, "`row` is NULL", |jobs| {
        Ok(FactsRow {
            row_set: input.number,
            row: *item_at(jobs.input_rows(job, input)?, index)?,
        })
    })
}

/// @brief Frees claimed jobs and their facts. Passing NULL does nothing.
/// @param jobs Jobs to free, or NULL.
///
/// # Safety
/// `jobs` must be NULL or a live pointer returned by `facts_frontier_claim`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_claimed_jobs_free(jobs: *mut FactsClaimedJobs) {
    // SAFETY: forwarded from caller.
    unsafe { free(jobs) };
}

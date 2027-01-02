//! Everything that a fact was made from.

use std::mem::MaybeUninit;

use facts_core::{LineageFact, LineageJob, LineageRead, RuleId};

use crate::batch::FactsBatch;
use crate::data::{FactsData, FactsRow, count_of, read_data};
use crate::error::{FactsError, FactsErrorCode, Failure};
use crate::guard;
use crate::handles::{FactsCancel, FactsPartition, PartitionHandle, get_partition};
use crate::job_queries::{FactsJobReference, KeySets, input_of};
use crate::pages::{Listed, free, item_at, row_at};
use crate::types::{FactsAttemptId, FactsInputId};

/// A fact with all jobs and facts that it was made from, owned by the caller and freed with
/// `facts_lineage_free`. It can be read until its engine is closed, as `FactsData`.
///
/// Its facts and jobs are numbered from 0. Fact 0 is the one that was asked for. Each job comes after the
/// jobs that output what it read.
pub struct FactsLineage(Listed<LineageFact, Jobs>);

impl std::fmt::Debug for FactsLineage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FactsLineage")
            .finish_non_exhaustive()
    }
}

struct Jobs {
    jobs: Vec<LineageJob>,
    keys: KeySets,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsLineageFact {
    /// Can be an old version of the fact, if it changed since.
    pub fact: FactsRow,
    /// Whether the user entered it, although rules output its kind.
    pub is_manual: bool,
    /// Whether a job output it. Otherwise it was recorded or entered.
    pub has_job: bool,
    /// Number of the job. 0 if there is none.
    pub job: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsLineageJob {
    pub job: FactsJobReference,
    /// The attempt that output the facts. A later one with the same result does not replace it.
    pub attempt: FactsAttemptId,
    /// There is one for each input of the rule. See `facts_get_lineage_read`.
    pub read_count: u32,
}

/// What a job read for an input.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsLineageRead {
    pub input: FactsInputId,
    /// 0 if it found nothing. See `facts_get_lineage_read_fact`.
    pub fact_count: u32,
}

impl FactsLineage {
    fn new(lineage: facts_core::Lineage, partition: &PartitionHandle) -> Result<Self, Failure> {
        let keys = KeySets {
            first: count_of(&lineage.values)?,
        };
        let mut row_sets = lineage.values;
        row_sets.extend(lineage.keys);
        let jobs = Jobs {
            jobs: lineage.jobs,
            keys,
        };
        Listed::new(partition, row_sets, lineage.facts, jobs).map(Self)
    }

    fn fact(&self, index: u32) -> Result<FactsLineageFact, Failure> {
        let fact = self.0.item(index)?;
        Ok(FactsLineageFact {
            fact: row_at(fact.row, 0)?,
            is_manual: fact.is_manual,
            has_job: fact.job.is_some(),
            job: fact.job.map_or(Ok(0), number_of)?,
        })
    }

    fn job(&self, index: u32) -> Result<FactsLineageJob, Failure> {
        let Jobs { jobs, keys } = &self.0.more;
        let job = item_at(jobs, index)?;
        Ok(FactsLineageJob {
            job: FactsJobReference::new(&job.job, keys.first)?,
            attempt: job.attempt.into(),
            read_count: count_of(&job.reads)?,
        })
    }

    fn read_of(&self, job: u32, read: u32) -> Result<(RuleId, &LineageRead), Failure> {
        let job = item_at(&self.0.more.jobs, job)?;
        Ok((job.job.rule, item_at(&job.reads, read)?))
    }

    fn read(&self, job: u32, index: u32) -> Result<FactsLineageRead, Failure> {
        let (rule, read) = self.read_of(job, index)?;
        Ok(FactsLineageRead {
            input: input_of(rule, read.input),
            fact_count: count_of(&read.facts)?,
        })
    }

    fn read_fact(&self, job: u32, read: u32, index: u32) -> Result<u32, Failure> {
        let (_, read) = self.read_of(job, read)?;
        number_of(*item_at(&read.facts, index)?)
    }
}

fn number_of(index: usize) -> Result<u32, Failure> {
    u32::try_from(index).map_err(|err| Failure::internal(format!("a number exceeds u32: {err}")))
}

/// @brief Finds everything that the current version of a fact was made from.
///
/// Its jobs may have read old versions of facts, if something changed since. Those versions are
/// returned, as they were.
/// @param partition Open partition handle.
/// @param key Batch with exactly one key, and no other properties.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] lineage Receives the lineage (caller frees with `facts_lineage_free`), or NULL if
/// there is no such fact now.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_VALUE `key` does not have exactly one valid key.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` or `cancel` is invalid or closed.
/// @retval FACTS_ERROR_CANCELLED The call was cancelled.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata or rows are damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_lineage(
    partition: FactsPartition,
    key: Option<&FactsBatch>,
    cancel: FactsCancel,
    lineage: Option<&mut MaybeUninit<*mut FactsLineage>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let key = key.ok_or_else(|| Failure::invalid_argument("`key` is NULL"))?;
        let lineage_out = lineage.ok_or_else(|| Failure::invalid_argument("`lineage` is NULL"))?;
        let handle = get_partition(partition)?;
        handle.run("facts_query_lineage", cancel, |stopped| {
            let found = handle.engine.lock_state(stopped)?.engine_mut()?.lineage(
                handle.partition_id,
                &key.inner,
                stopped,
            )?;
            let found = found
                .map(|found| FactsLineage::new(found, &handle))
                .transpose()?;
            lineage_out
                .write(found.map_or(std::ptr::null_mut(), |found| Box::into_raw(Box::new(found))));
            Ok(())
        })
    })
}

/// Does the work of a getter.
fn get<T>(
    lineage: Option<&FactsLineage>,
    value: Option<&mut MaybeUninit<T>>,
    null_message: &'static str,
    read: impl FnOnce(&FactsLineage) -> Result<T, Failure>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let lineage = lineage.ok_or_else(|| Failure::invalid_argument("`lineage` is NULL"))?;
        read_data(&lineage.0.facts, value, null_message, |_| read(lineage))
    })
}

/// @brief Counts the facts of a lineage.
/// @param lineage Lineage to read.
/// @param[out] count Receives their number.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `lineage` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_lineage_fact_count(
    lineage: Option<&FactsLineage>,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    get(lineage, count, "`count` is NULL", |lineage| {
        count_of(&lineage.0.items)
    })
}

/// @brief Counts the jobs of a lineage.
/// @param lineage Lineage to read.
/// @param[out] count Receives their number.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `lineage` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_lineage_job_count(
    lineage: Option<&FactsLineage>,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    get(lineage, count, "`count` is NULL", |lineage| {
        count_of(&lineage.0.more.jobs)
    })
}

/// @brief Returns the values of the facts of a lineage, and the keys of its jobs. Read them as those
/// of `facts_query_next`.
/// @param lineage Lineage to read.
/// @param[out] facts Receives the facts. They belong to `lineage` and are freed with it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `lineage` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_lineage_facts(
    lineage: Option<&FactsLineage>,
    facts: Option<&mut MaybeUninit<*const FactsData>>,
) -> FactsErrorCode {
    get(lineage, facts, "`facts` is NULL", |lineage| {
        Ok(std::ptr::from_ref(&lineage.0.facts))
    })
}

/// @brief Reads a fact of a lineage.
/// @param lineage Lineage to read.
/// @param index Which one, less than `facts_lineage_fact_count`.
/// @param[out] fact Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `lineage` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_lineage_fact(
    lineage: Option<&FactsLineage>,
    index: u32,
    fact: Option<&mut MaybeUninit<FactsLineageFact>>,
) -> FactsErrorCode {
    get(lineage, fact, "`fact` is NULL", |lineage| {
        lineage.fact(index)
    })
}

/// @brief Reads a job of a lineage.
/// @param lineage Lineage to read.
/// @param index Which one, less than `facts_lineage_job_count`.
/// @param[out] job Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `lineage` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_lineage_job(
    lineage: Option<&FactsLineage>,
    index: u32,
    job: Option<&mut MaybeUninit<FactsLineageJob>>,
) -> FactsErrorCode {
    get(lineage, job, "`job` is NULL", |lineage| lineage.job(index))
}

/// @brief Reads for which input a job of a lineage read something.
/// @param lineage Lineage to read.
/// @param job Which one, less than `facts_lineage_job_count`.
/// @param index Which one, less than `read_count`.
/// @param[out] read Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `job` or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `lineage` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_lineage_read(
    lineage: Option<&FactsLineage>,
    job: u32,
    index: u32,
    read: Option<&mut MaybeUninit<FactsLineageRead>>,
) -> FactsErrorCode {
    get(lineage, read, "`read` is NULL", |lineage| {
        lineage.read(job, index)
    })
}

/// @brief Finds a fact that a job of a lineage read.
/// @param lineage Lineage to read.
/// @param job Which one, less than `facts_lineage_job_count`.
/// @param read Which one, less than `read_count`.
/// @param index Which one, less than `fact_count`.
/// @param[out] fact Receives the number of the fact, for `facts_get_lineage_fact`.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `job` or `read` or `index` is out of
/// range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `lineage` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_lineage_read_fact(
    lineage: Option<&FactsLineage>,
    job: u32,
    read: u32,
    index: u32,
    fact: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    get(lineage, fact, "`fact` is NULL", |lineage| {
        lineage.read_fact(job, read, index)
    })
}

/// @brief Frees a lineage and its facts. Passing NULL does nothing.
/// @param lineage Lineage to free, or NULL.
///
/// # Safety
/// `lineage` must be NULL or a live pointer returned by `facts_query_lineage`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_lineage_free(lineage: *mut FactsLineage) {
    // SAFETY: forwarded from caller.
    unsafe { free(lineage) }
}

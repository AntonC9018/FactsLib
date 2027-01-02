//! Queries of the attempts and runs that were saved.

use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use facts_core::{
    AttemptEnding, AttemptId, AttemptQuery, AttemptRecord, AttemptsOf, Detail, FactBatch, Filter,
    PageRequest, RuleId, RunEnding, RunId, Schema, StoredRun, Timestamp,
};

use crate::data::{FactsData, count_of};
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{FactsCancel, FactsPartition, FactsQuery, PartitionHandle};
use crate::job_queries::{
    FactsInputChange, FactsJobReference, FactsStaleReasons, KeySets, read_job_filter,
};
use crate::pages::{
    Listed, Queried, QueryPage, Read, count_items, free, get, get_facts, item_at, next_page,
};
use crate::query::{FactsFilter, open_query};
use crate::types::{
    FactsAttemptId, FactsImplementationVersion, FactsRuleId, FactsRunId, FactsTimestamp,
    bytes_to_facts_text,
};

/// How an attempt ended.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsAttemptEnding {
    /// It has not ended.
    FactsAttemptRunning = 0,
    /// Its result counts.
    FactsAttemptAccepted = 1,
    /// What the job read changed while it ran, so its result does not count.
    FactsAttemptRejected = 2,
    FactsAttemptFailed = 3,
    /// The chunk ended before the job had a result.
    FactsAttemptCancelled = 4,
    /// The process ended before the chunk did, so nothing says how the job went.
    FactsAttemptInterrupted = 5,
}

impl From<Option<&AttemptEnding>> for FactsAttemptEnding {
    fn from(ending: Option<&AttemptEnding>) -> Self {
        match ending {
            None => Self::FactsAttemptRunning,
            Some(AttemptEnding::Accepted) => Self::FactsAttemptAccepted,
            Some(AttemptEnding::Rejected) => Self::FactsAttemptRejected,
            Some(AttemptEnding::Failed(_)) => Self::FactsAttemptFailed,
            Some(AttemptEnding::Cancelled) => Self::FactsAttemptCancelled,
            Some(AttemptEnding::Interrupted) => Self::FactsAttemptInterrupted,
        }
    }
}

/// How a run ended.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsRunEnding {
    /// It has not ended.
    FactsRunOpen = 0,
    /// The host reached the end of its work, even if jobs failed.
    FactsRunFinished = 1,
    /// The host left it early.
    FactsRunCancelled = 2,
    /// Its process ended first, as a later run found.
    FactsRunInterrupted = 3,
}

impl From<Option<RunEnding>> for FactsRunEnding {
    fn from(ending: Option<RunEnding>) -> Self {
        match ending {
            None => Self::FactsRunOpen,
            Some(RunEnding::Finished) => Self::FactsRunFinished,
            Some(RunEnding::Cancelled) => Self::FactsRunCancelled,
            Some(RunEnding::Interrupted) => Self::FactsRunInterrupted,
        }
    }
}

/// One time that a job ran.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsAttemptRecord {
    pub id: FactsAttemptId,
    pub run: FactsRunId,
    pub job: FactsJobReference,
    /// That of the rule's code when it ran.
    pub implementation_version: FactsImplementationVersion,
    pub started_at: FactsTimestamp,
    /// 0 while it runs, or if nobody knows when it was interrupted.
    pub ended_at: FactsTimestamp,
    pub ending: FactsAttemptEnding,
    /// Empty if it did not fail.
    pub error: FactsText,
    /// Empty unless the query was opened with one of the functions for details. So are `reasons` and
    /// `change_count`.
    pub error_details: FactsText,
    /// Why it ran, compared with the attempt before. Any combination of them.
    pub reasons: MaybeUninit<FactsStaleReasons>,
    /// See `facts_get_attempt_change`.
    pub change_count: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsRunRecord {
    pub id: FactsRunId,
    pub started_at: FactsTimestamp,
    /// 0 while it is open, or if nobody knows when it was interrupted.
    pub ended_at: FactsTimestamp,
    pub ending: FactsRunEnding,
}

/// Like [`AttemptsOf`].
#[derive(Debug)]
enum OwnedAttemptsOf {
    Rule {
        rule: RuleId,
        filter: Option<Filter>,
    },
    Run(RunId),
}

impl OwnedAttemptsOf {
    fn borrow(&self) -> AttemptsOf<'_> {
        match self {
            Self::Rule { rule, filter } => AttemptsOf::Rule {
                rule: *rule,
                filter: filter.as_ref(),
            },
            Self::Run(run) => AttemptsOf::Run(*run),
        }
    }
}

#[derive(Debug)]
pub(crate) struct AttemptsQuery {
    of: OwnedAttemptsOf,
    detail: Detail,
    after: Option<AttemptId>,
}

#[derive(Debug, Default)]
pub(crate) struct RunsQuery {
    after: Option<RunId>,
}

/// A page of attempts, owned by the caller and freed with `facts_attempt_page_free`. The newest come
/// first. It can be read until its engine is closed, as `FactsData`.
pub struct FactsAttemptPage(Listed<AttemptRecord, KeySets>);

impl std::fmt::Debug for FactsAttemptPage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FactsAttemptPage")
            .finish_non_exhaustive()
    }
}

/// A page of runs, owned by the caller and freed with `facts_run_page_free`. The newest come first.
/// It can be read until its engine is closed, as `FactsData`.
pub struct FactsRunPage(Listed<StoredRun>);

impl std::fmt::Debug for FactsRunPage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FactsRunPage")
            .finish_non_exhaustive()
    }
}

impl QueryPage for FactsAttemptPage {
    type Query = AttemptsQuery;
    const WRONG_QUERY: &'static str = "`query` does not read attempts";

    fn query_of(queried: &mut Queried) -> Option<&mut AttemptsQuery> {
        if let Queried::Attempts(query) = queried {
            Some(query)
        } else {
            None
        }
    }

    fn read(
        query: &mut AttemptsQuery,
        partition: &PartitionHandle,
        max_rows: u32,
        stopped: &Arc<AtomicBool>,
    ) -> Result<Read<Self>, Failure> {
        let attempt_query = AttemptQuery {
            of: query.of.borrow(),
            detail: query.detail,
        };
        let request = PageRequest {
            after: query.after,
            max_rows,
            cancelled: stopped,
        };
        let page = partition
            .engine
            .lock_state(stopped)?
            .engine_mut()?
            .attempts(partition.partition_id, &attempt_query, &request)?;
        let keys = KeySets {
            first: count_of(&page.facts)?,
        };
        let mut row_sets = page.facts;
        row_sets.extend(page.keys);
        let read = Read {
            page: Self(Listed::new(partition, row_sets, page.attempts, keys)?),
            is_last: page.next_after.is_none(),
        };
        query.after = page.next_after;
        Ok(read)
    }

    fn is_empty(&self) -> bool {
        self.0.items.is_empty()
    }
}

impl QueryPage for FactsRunPage {
    type Query = RunsQuery;
    const WRONG_QUERY: &'static str = "`query` does not read runs";

    fn query_of(queried: &mut Queried) -> Option<&mut RunsQuery> {
        if let Queried::Runs(query) = queried {
            Some(query)
        } else {
            None
        }
    }

    fn read(
        query: &mut RunsQuery,
        partition: &PartitionHandle,
        max_rows: u32,
        stopped: &Arc<AtomicBool>,
    ) -> Result<Read<Self>, Failure> {
        let request = PageRequest {
            after: query.after,
            max_rows,
            cancelled: stopped,
        };
        let page = partition
            .engine
            .lock_state(stopped)?
            .engine_mut()?
            .runs(partition.partition_id, &request)?;
        let read = Read {
            page: Self(Listed::new(
                partition,
                Vec::<(_, FactBatch)>::new(),
                page.runs,
                (),
            )?),
            is_last: page.next_after.is_none(),
        };
        query.after = page.next_after;
        Ok(read)
    }

    fn is_empty(&self) -> bool {
        self.0.items.is_empty()
    }
}

impl Listed<AttemptRecord, KeySets> {
    fn attempt(&self, index: u32) -> Result<FactsAttemptRecord, Failure> {
        let attempt = self.item(index)?;
        let (error, error_details) = if let Some(AttemptEnding::Failed(failure)) = &attempt.ending {
            (failure.message.as_str(), failure.details.as_str())
        } else {
            ("", "")
        };
        Ok(FactsAttemptRecord {
            id: attempt.attempt.into(),
            run: attempt.run.into(),
            job: FactsJobReference::new(&attempt.job, self.more.first)?,
            implementation_version: attempt.implementation_version.into(),
            started_at: attempt.started_at.into(),
            ended_at: end_time(attempt.ended_at),
            ending: attempt.ending.as_ref().into(),
            error: bytes_to_facts_text(error.as_bytes()),
            error_details: bytes_to_facts_text(error_details.as_bytes()),
            reasons: FactsStaleReasons::flags_of(attempt.reasons),
            change_count: count_of(&attempt.changes)?,
        })
    }

    fn change(&self, attempt: u32, index: u32) -> Result<FactsInputChange, Failure> {
        let attempt = self.item(attempt)?;
        FactsInputChange::new(attempt.job.rule, item_at(&attempt.changes, index)?)
    }
}

impl Listed<StoredRun> {
    fn run(&self, index: u32) -> Result<FactsRunRecord, Failure> {
        let run = self.item(index)?;
        Ok(FactsRunRecord {
            id: run.run.into(),
            started_at: run.started_at.into(),
            ended_at: end_time(run.ended_at),
            ending: run.ending.into(),
        })
    }
}

fn end_time(ended_at: Option<Timestamp>) -> FactsTimestamp {
    ended_at.map_or(FactsTimestamp { ticks: 0 }, FactsTimestamp::from)
}

/// Does the work of the C function `name`, which opens a query of attempts.
fn open_attempt_query(
    (name, detail): (&'static str, Detail),
    partition: FactsPartition,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
    of: impl FnOnce(&Arc<Schema>) -> Result<OwnedAttemptsOf, Failure>,
) -> FactsErrorCode {
    guard::call(error, || {
        let query = query.ok_or_else(|| Failure::invalid_argument("`query` is NULL"))?;
        open_query(name, partition, query, |schema| {
            Ok(Queried::Attempts(AttemptsQuery {
                of: of(schema)?,
                detail,
                after: None,
            }))
        })
    })
}

/// @brief Opens a query for the attempts of the jobs of `rule`, the newest first.
///
/// Read it with `facts_query_next_attempts`. It also finds those of jobs that no longer exist because
/// their anchor fact is gone.
/// @param partition Open partition handle.
/// @param rule Rule id.
/// @param filter Optional filter built for the kind of the rule's anchor on the same engine, or NULL.
/// It can only use properties of the key. Otherwise `facts_query_next_attempts` returns
/// `FACTS_ERROR_INVALID_VALUE`. Must be NULL for a rule without an anchor.
/// @param[out] query Receives the opened query handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or rule, or malformed filter.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_attempts(
    partition: FactsPartition,
    rule: FactsRuleId,
    filter: Option<&FactsFilter>,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let call = ("facts_query_attempts", Detail::Summary);
    open_attempt_query(call, partition, query, error, |schema| {
        let rule = RuleId::from(rule);
        let filter = read_job_filter(schema, rule, filter)?;
        Ok(OwnedAttemptsOf::Rule { rule, filter })
    })
}

/// @brief Like `facts_query_attempts`, but also finds why each ran, what changed, and the details of
/// errors.
///
/// It compares what each attempt read with what the attempt before it did.
/// @param partition Open partition handle.
/// @param rule Rule id.
/// @param filter Optional filter built for the kind of the rule's anchor on the same engine, or NULL.
/// It can only use properties of the key. Otherwise `facts_query_next_attempts` returns
/// `FACTS_ERROR_INVALID_VALUE`. Must be NULL for a rule without an anchor.
/// @param[out] query Receives the opened query handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer or rule, or malformed filter.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_attempt_details(
    partition: FactsPartition,
    rule: FactsRuleId,
    filter: Option<&FactsFilter>,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let call = ("facts_query_attempt_details", Detail::Full);
    open_attempt_query(call, partition, query, error, |schema| {
        let rule = RuleId::from(rule);
        let filter = read_job_filter(schema, rule, filter)?;
        Ok(OwnedAttemptsOf::Rule { rule, filter })
    })
}

/// @brief Opens a query for the attempts of a run, the newest first.
///
/// Read it with `facts_query_next_attempts`.
/// @param partition Open partition handle.
/// @param run Run id. There are no attempts if it is not one of `partition`.
/// @param[out] query Receives the opened query handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_run_attempts(
    partition: FactsPartition,
    run: FactsRunId,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let call = ("facts_query_run_attempts", Detail::Summary);
    open_attempt_query(call, partition, query, error, |_| {
        Ok(OwnedAttemptsOf::Run(run.into()))
    })
}

/// @brief Like `facts_query_run_attempts`, but also finds why each ran, what changed, and the details
/// of errors.
///
/// It compares what each attempt read with what the attempt before it did.
/// @param partition Open partition handle.
/// @param run Run id. There are no attempts if it is not one of `partition`.
/// @param[out] query Receives the opened query handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_run_attempt_details(
    partition: FactsPartition,
    run: FactsRunId,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let call = ("facts_query_run_attempt_details", Detail::Full);
    open_attempt_query(call, partition, query, error, |_| {
        Ok(OwnedAttemptsOf::Run(run.into()))
    })
}

/// @brief Opens a query for the runs of `partition`, the newest first. Read it with
/// `facts_query_next_runs`.
/// @param partition Open partition handle.
/// @param[out] query Receives the opened query handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_runs(
    partition: FactsPartition,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let query = query.ok_or_else(|| Failure::invalid_argument("`query` is NULL"))?;
        open_query("facts_query_runs", partition, query, |_| {
            Ok(Queried::Runs(RunsQuery::default()))
        })
    })
}

/// @brief Reads the next page of attempts from `query`. Sets `*page` to NULL after the last page.
/// @param query Query opened with `facts_query_attempts`, `facts_query_run_attempts`, or one of them
/// with details.
/// @param max_rows Maximum number of rows to return in this page.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] page Receives the new page (caller frees with `facts_attempt_page_free`), or NULL.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `query` reads something else.
/// @retval FACTS_ERROR_INVALID_VALUE `max_rows` is 0, or the filter of the query uses a property that
/// is not of the key.
/// @retval FACTS_ERROR_INVALID_HANDLE `query`, `cancel`, or a parent handle is invalid or closed.
/// @retval FACTS_ERROR_CANCELLED The query was cancelled.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata or rows are damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_next_attempts(
    query: FactsQuery,
    max_rows: u32,
    cancel: FactsCancel,
    page: Option<&mut MaybeUninit<*mut FactsAttemptPage>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let request = (query, max_rows, cancel);
    next_page(
        "facts_query_next_attempts",
        request,
        (page, "`page` is NULL"),
        error,
    )
}

/// @brief Counts the attempts of a page.
/// @param page Page to read.
/// @param[out] count Receives their number.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_attempt_page_count(
    page: Option<&FactsAttemptPage>,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    count_items(page.map(|page| &page.0), count)
}

/// @brief Returns the facts and keys that the attempts of a page name. Read them as those of
/// `facts_query_next`.
/// @param page Page to read.
/// @param[out] facts Receives the facts. They belong to `page` and are freed with it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_attempt_page_facts(
    page: Option<&FactsAttemptPage>,
    facts: Option<&mut MaybeUninit<*const FactsData>>,
) -> FactsErrorCode {
    get_facts(page.map(|page| &page.0), facts)
}

/// @brief Frees a page of attempts and its facts. Passing NULL does nothing.
/// @param page Page to free, or NULL.
///
/// # Safety
/// `page` must be NULL or a live pointer returned by `facts_query_next_attempts`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_attempt_page_free(page: *mut FactsAttemptPage) {
    // SAFETY: forwarded from caller.
    unsafe { free(page) }
}

/// @brief Reads an attempt. Its texts stay valid until `page` is freed.
/// @param page Page to read.
/// @param index Which one, less than `facts_attempt_page_count`.
/// @param[out] attempt Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_attempt(
    page: Option<&FactsAttemptPage>,
    index: u32,
    attempt: Option<&mut MaybeUninit<FactsAttemptRecord>>,
) -> FactsErrorCode {
    get(
        page.map(|page| &page.0),
        attempt,
        "`attempt` is NULL",
        |page| page.attempt(index),
    )
}

/// @brief Reads what an attempt read and the one before it did not.
/// @param page Page to read.
/// @param attempt Which one, less than `facts_attempt_page_count`.
/// @param index Which one, less than `change_count`.
/// @param[out] change Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `attempt` or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_attempt_change(
    page: Option<&FactsAttemptPage>,
    attempt: u32,
    index: u32,
    change: Option<&mut MaybeUninit<FactsInputChange>>,
) -> FactsErrorCode {
    get(
        page.map(|page| &page.0),
        change,
        "`change` is NULL",
        |page| page.change(attempt, index),
    )
}

/// @brief Reads the next page of runs from `query`. Sets `*page` to NULL after the last page.
/// @param query Query opened with `facts_query_runs`.
/// @param max_rows Maximum number of rows to return in this page.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] page Receives the new page (caller frees with `facts_run_page_free`), or NULL.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `query` reads something else.
/// @retval FACTS_ERROR_INVALID_VALUE `max_rows` is 0.
/// @retval FACTS_ERROR_INVALID_HANDLE `query`, `cancel`, or a parent handle is invalid or closed.
/// @retval FACTS_ERROR_CANCELLED The query was cancelled.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata or rows are damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_next_runs(
    query: FactsQuery,
    max_rows: u32,
    cancel: FactsCancel,
    page: Option<&mut MaybeUninit<*mut FactsRunPage>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let request = (query, max_rows, cancel);
    next_page(
        "facts_query_next_runs",
        request,
        (page, "`page` is NULL"),
        error,
    )
}

/// @brief Counts the runs of a page.
/// @param page Page to read.
/// @param[out] count Receives their number.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_run_page_count(
    page: Option<&FactsRunPage>,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    count_items(page.map(|page| &page.0), count)
}

/// @brief Frees a page of runs. Passing NULL does nothing.
/// @param page Page to free, or NULL.
///
/// # Safety
/// `page` must be NULL or a live pointer returned by `facts_query_next_runs`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_run_page_free(page: *mut FactsRunPage) {
    // SAFETY: forwarded from caller.
    unsafe { free(page) }
}

/// @brief Reads a run.
/// @param page Page to read.
/// @param index Which one, less than `facts_run_page_count`.
/// @param[out] run Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_run(
    page: Option<&FactsRunPage>,
    index: u32,
    run: Option<&mut MaybeUninit<FactsRunRecord>>,
) -> FactsErrorCode {
    get(page.map(|page| &page.0), run, "`run` is NULL", |page| {
        page.run(index)
    })
}

//! Queries of the states of jobs.

use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use facts_core::{
    Detail, Filter, InputChange, InputId, JobCursor, JobQuery, JobReference, JobStates, JobStatus,
    MissingInput, PageRequest, RuleId, Schema, StaleReasons,
};

use crate::data::{FactsData, FactsRow, count_of};
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{FactsCancel, FactsPartition, FactsQuery, PartitionHandle};
use crate::pages::{
    Listed, NO_ROW, Queried, QueryPage, Read, count_items, free, get, get_facts, item_at,
    next_page, optional_row, row_at,
};
use crate::query::{FactsFilter, open_query};
use crate::types::{
    FACTS_ALL_RULES, FactsInputId, FactsRuleId, bytes_to_facts_text, flags_if, read_flags,
};

/// States of a job. It can be in several.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsJobStates {
    /// It need not run, and neither must any job that it depends on.
    FactsJobUpToDate = 1,
    /// It need not run, but a job that it depends on must or may.
    FactsJobPotentiallyAffected = 2,
    /// It must run.
    FactsJobStale = 4,
    /// Stale, and the latest attempt failed, and nothing that the job depends on changed since.
    FactsJobFailed = 8,
    /// Stale, and its rule needs a fact that is missing.
    FactsJobBlockedByMissingFact = 16,
    /// Stale, and a job that it depends on must or may run too.
    FactsJobBlockedByJobAbove = 32,
}

impl FactsJobStates {
    const ALL: [(Self, JobStates); 6] = [
        (Self::FactsJobUpToDate, JobStates::UP_TO_DATE),
        (
            Self::FactsJobPotentiallyAffected,
            JobStates::POTENTIALLY_AFFECTED,
        ),
        (Self::FactsJobStale, JobStates::STALE),
        (Self::FactsJobFailed, JobStates::FAILED),
        (
            Self::FactsJobBlockedByMissingFact,
            JobStates::BLOCKED_BY_MISSING_FACT,
        ),
        (
            Self::FactsJobBlockedByJobAbove,
            JobStates::BLOCKED_BY_JOB_ABOVE,
        ),
    ];

    pub(crate) const fn bits(self) -> u32 {
        match self {
            Self::FactsJobUpToDate => 1,
            Self::FactsJobPotentiallyAffected => 2,
            Self::FactsJobStale => 4,
            Self::FactsJobFailed => 8,
            Self::FactsJobBlockedByMissingFact => 16,
            Self::FactsJobBlockedByJobAbove => 32,
        }
    }

    fn flags_of(states: JobStates) -> MaybeUninit<Self> {
        flags_if(Self::ALL.map(|(flag, state)| (states.contains(state), flag.bits())))
    }

    fn parse(flags: u32) -> Result<JobStates, Failure> {
        let known = Self::ALL
            .iter()
            .fold(0, |bits, (flag, _)| bits | flag.bits());
        if flags == 0 || flags & !known != 0 {
            return Err(Failure::invalid_argument(
                "`states` must have at least one state, and no unknown ones",
            ));
        }
        Ok(Self::ALL
            .iter()
            .filter(|(flag, _)| flags & flag.bits() != 0)
            .fold(JobStates::default(), |all, (_, state)| all | *state))
    }
}

/// Why a job must run. It can have several reasons.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsStaleReasons {
    FactsStaleNeverRan = 1,
    /// An input changed, appeared or is gone, or a lookup finds something else.
    FactsStaleInputsChanged = 2,
    FactsStaleImplementationVersionChanged = 4,
    /// It failed, was rejected or was stopped, or it still runs.
    FactsStaleLatestAttemptNotAccepted = 8,
    /// The user asked for the job to run again, and no result was accepted since.
    FactsStaleRerunRequested = 16,
}

impl FactsStaleReasons {
    pub(crate) const fn bits(self) -> u32 {
        match self {
            Self::FactsStaleNeverRan => 1,
            Self::FactsStaleInputsChanged => 2,
            Self::FactsStaleImplementationVersionChanged => 4,
            Self::FactsStaleLatestAttemptNotAccepted => 8,
            Self::FactsStaleRerunRequested => 16,
        }
    }

    pub(crate) fn flags_of(reasons: StaleReasons) -> MaybeUninit<Self> {
        flags_if([
            (reasons.never_ran, Self::FactsStaleNeverRan.bits()),
            (reasons.inputs_changed, Self::FactsStaleInputsChanged.bits()),
            (
                reasons.implementation_version_changed,
                Self::FactsStaleImplementationVersionChanged.bits(),
            ),
            (
                reasons.latest_attempt_not_accepted,
                Self::FactsStaleLatestAttemptNotAccepted.bits(),
            ),
            (
                reasons.rerun_requested,
                Self::FactsStaleRerunRequested.bits(),
            ),
        ])
    }
}

/// Names a job: its rule, and the key of its anchor fact.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsJobReference {
    pub rule: FactsRuleId,
    /// Whether the rule has an anchor.
    pub has_key: bool,
    /// Has only the key of the anchor fact of the job. Row 0 of row set 0 if the rule has none.
    pub key: FactsRow,
}

impl FactsJobReference {
    pub(crate) const NONE: Self = Self {
        rule: FactsRuleId { number: 0 },
        has_key: false,
        key: NO_ROW,
    };

    /// `first` is the row set of the first batch of keys.
    pub(crate) fn new(job: &JobReference, first: u32) -> Result<Self, Failure> {
        Ok(Self {
            rule: job.rule.into(),
            has_key: job.key.is_some(),
            key: optional_row(job.key, first)?,
        })
    }
}

/// A job as it was when the first page of its query was read.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsJob {
    pub job: FactsJobReference,
    /// Any combination of them.
    pub states: MaybeUninit<FactsJobStates>,
    /// Any combination of them. There are none if the job need not run, or must only run because a fact
    /// that it needs is missing.
    pub reasons: MaybeUninit<FactsStaleReasons>,
    /// Of the latest attempt, if it failed. Empty otherwise.
    pub error: FactsText,
    /// Empty unless the query was opened with `facts_query_job_details`. So are the counts below.
    pub error_details: FactsText,
    /// See `facts_get_job_change`.
    pub change_count: u32,
    /// See `facts_get_missing_input`.
    pub missing_input_count: u32,
    /// See `facts_get_job_above`.
    pub job_above_count: u32,
}

/// A fact that a job read before and now, if something that the job depends on differs. A lookup that finds
/// several facts where there should be one reads none.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsInputChange {
    pub input: FactsInputId,
    /// False if the fact appeared.
    pub has_before: bool,
    /// Row 0 of row set 0 if there is none.
    pub before: FactsRow,
    /// False if the fact is gone.
    pub has_after: bool,
    /// Row 0 of row set 0 if there is none.
    pub after: FactsRow,
}

impl FactsInputChange {
    /// `rule` is the one that read the facts, which are in the first row sets.
    pub(crate) fn new(rule: RuleId, change: &InputChange) -> Result<Self, Failure> {
        Ok(Self {
            input: input_of(rule, change.input),
            has_before: change.before.is_some(),
            before: optional_row(change.before, 0)?,
            has_after: change.after.is_some(),
            after: optional_row(change.after, 0)?,
        })
    }
}

/// An input that lacks something that its rule needs.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsMissingInput {
    pub input: FactsInputId,
    /// How many facts of earlier sets no fact was found for. 0 if it is enough that nothing was found.
    /// See `facts_get_fact_without_match`.
    pub fact_without_match_count: u32,
}

/// Where the keys of a page are, after the facts that changed.
#[derive(Debug, Clone, Copy)]
pub(crate) struct KeySets {
    /// The row set of the first batch of keys.
    pub(crate) first: u32,
}

#[derive(Debug)]
pub(crate) struct JobsQuery {
    rule: Option<RuleId>,
    states: JobStates,
    filter: Option<Filter>,
    detail: Detail,
    after: Option<JobCursor>,
}

/// A page of jobs, owned by the caller and freed with `facts_job_page_free`. It can be read until its
/// engine is closed, as `FactsData`.
pub struct FactsJobPage(Listed<JobStatus, KeySets>);

impl std::fmt::Debug for FactsJobPage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FactsJobPage")
            .finish_non_exhaustive()
    }
}

impl QueryPage for FactsJobPage {
    type Query = JobsQuery;
    const WRONG_QUERY: &'static str = "`query` does not read jobs";

    fn query_of(queried: &mut Queried) -> Option<&mut JobsQuery> {
        if let Queried::Jobs(query) = queried {
            Some(query)
        } else {
            None
        }
    }

    fn read(
        query: &mut JobsQuery,
        partition: &PartitionHandle,
        max_rows: u32,
        stopped: &Arc<AtomicBool>,
    ) -> Result<Read<Self>, Failure> {
        let job_query = JobQuery {
            rule: query.rule,
            states: query.states,
            filter: query.filter.as_ref(),
            detail: query.detail,
        };
        let request = PageRequest {
            after: query.after.clone(),
            max_rows,
            cancelled: stopped,
        };
        let page = partition.engine.lock_state(stopped)?.engine_mut()?.jobs(
            partition.partition_id,
            &job_query,
            &request,
        )?;
        let is_last = page.next_after.is_none();
        let keys = KeySets {
            first: count_of(&page.facts)?,
        };
        let mut row_sets = page.facts;
        row_sets.extend(page.keys);
        let read = Read {
            page: Self(Listed::new(partition, row_sets, page.jobs, keys)?),
            is_last,
        };
        query.after = page.next_after;
        Ok(read)
    }

    fn is_empty(&self) -> bool {
        self.0.items.is_empty()
    }
}

impl Listed<JobStatus, KeySets> {
    fn job(&self, index: u32) -> Result<FactsJob, Failure> {
        let job = self.item(index)?;
        let (error, error_details) = job
            .failure
            .as_ref()
            .map_or(("", ""), |failure| (&failure.message, &failure.details));
        Ok(FactsJob {
            job: FactsJobReference::new(&job.job, self.more.first)?,
            states: FactsJobStates::flags_of(job.states),
            reasons: FactsStaleReasons::flags_of(job.reasons),
            error: bytes_to_facts_text(error.as_bytes()),
            error_details: bytes_to_facts_text(error_details.as_bytes()),
            change_count: count_of(&job.changes)?,
            missing_input_count: count_of(&job.missing_inputs)?,
            job_above_count: count_of(&job.jobs_above)?,
        })
    }

    fn change(&self, job: u32, index: u32) -> Result<FactsInputChange, Failure> {
        let job = self.item(job)?;
        FactsInputChange::new(job.job.rule, item_at(&job.changes, index)?)
    }

    fn missing_input(&self, job: u32, index: u32) -> Result<FactsMissingInput, Failure> {
        let job = self.item(job)?;
        let missing = item_at(&job.missing_inputs, index)?;
        Ok(FactsMissingInput {
            input: input_of(job.job.rule, missing.input),
            fact_without_match_count: count_of(&missing.facts_without_match)?,
        })
    }

    fn fact_without_match(
        &self,
        job: u32,
        missing_input: u32,
        index: u32,
    ) -> Result<FactsRow, Failure> {
        let missing: &MissingInput = item_at(&self.item(job)?.missing_inputs, missing_input)?;
        row_at(
            *item_at(&missing.facts_without_match, index)?,
            self.more.first,
        )
    }

    fn job_above(&self, job: u32, index: u32) -> Result<FactsJobReference, Failure> {
        let above = item_at(&self.item(job)?.jobs_above, index)?;
        FactsJobReference::new(above, self.more.first)
    }
}

pub(crate) fn input_of(rule: RuleId, input: InputId) -> FactsInputId {
    FactsInputId {
        rule: rule.into(),
        number: input.0,
    }
}

/// Checks the rule and the filter of a query about the jobs of one rule.
pub(crate) fn read_job_filter(
    schema: &Arc<Schema>,
    rule: RuleId,
    filter: Option<&FactsFilter>,
) -> Result<Option<Filter>, Failure> {
    let rule = schema
        .rule(rule)
        .ok_or_else(|| Failure::invalid_argument("`rule` is out of range"))?;
    let Some(filter) = filter else {
        return Ok(None);
    };
    let (_, anchor) = rule.anchor().ok_or_else(|| {
        Failure::invalid_argument("`filter` must be NULL for a rule without an anchor")
    })?;
    filter.expression(anchor.kind, schema).map(Some)
}

/// Does the work of the C function `name`, which opens a query of jobs.
fn open_job_query(
    (name, detail): (&'static str, Detail),
    partition: FactsPartition,
    (rule, states, filter): (
        FactsRuleId,
        MaybeUninit<FactsJobStates>,
        Option<&FactsFilter>,
    ),
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let query = query.ok_or_else(|| Failure::invalid_argument("`query` is NULL"))?;
        // SAFETY: C callers pass a number.
        let states = FactsJobStates::parse(unsafe { read_flags(&states) })?;
        let rule = (rule != FACTS_ALL_RULES).then(|| RuleId::from(rule));
        open_query(name, partition, query, |schema| {
            let filter = match (rule, filter) {
                (Some(rule), filter) => read_job_filter(schema, rule, filter)?,
                (None, None) => None,
                (None, Some(_)) => {
                    return Err(Failure::invalid_argument(
                        "`filter` must be NULL for `FACTS_ALL_RULES`",
                    ));
                }
            };
            Ok(Queried::Jobs(JobsQuery {
                rule,
                states,
                filter,
                detail,
                after: None,
            }))
        })
    })
}

/// @brief Opens a query for the jobs of `partition` that are in some of `states`.
///
/// Read it with `facts_query_next_jobs`. It only reads: nothing runs, and nothing is saved.
/// @param partition Open partition handle.
/// @param rule Rule id, or `FACTS_ALL_RULES`.
/// @param states Finds the jobs in any of these states. Must have at least one.
/// @param filter Optional filter built for the kind of the rule's anchor on the same engine, or NULL.
/// It can only use properties of the key. Otherwise `facts_query_next_jobs` returns
/// `FACTS_ERROR_INVALID_VALUE`. Must be NULL for `FACTS_ALL_RULES`, and for a rule without an anchor.
/// @param[out] query Receives the opened query handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, rule or states, or malformed filter.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_jobs(
    partition: FactsPartition,
    rule: FactsRuleId,
    states: MaybeUninit<FactsJobStates>,
    filter: Option<&FactsFilter>,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let call = ("facts_query_jobs", Detail::Summary);
    open_job_query(call, partition, (rule, states, filter), query, error)
}

/// @brief Like `facts_query_jobs`, but also finds what changed, what is missing, which jobs must run
/// first, and the details of errors.
///
/// It reads more, so use it for the jobs that you show.
/// @param partition Open partition handle.
/// @param rule Rule id, or `FACTS_ALL_RULES`.
/// @param states Finds the jobs in any of these states. Must have at least one.
/// @param filter Optional filter built for the kind of the rule's anchor on the same engine, or NULL.
/// It can only use properties of the key. Otherwise `facts_query_next_jobs` returns
/// `FACTS_ERROR_INVALID_VALUE`. Must be NULL for `FACTS_ALL_RULES`, and for a rule without an anchor.
/// @param[out] query Receives the opened query handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, rule or states, or malformed filter.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_job_details(
    partition: FactsPartition,
    rule: FactsRuleId,
    states: MaybeUninit<FactsJobStates>,
    filter: Option<&FactsFilter>,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let call = ("facts_query_job_details", Detail::Full);
    open_job_query(call, partition, (rule, states, filter), query, error)
}

/// @brief Reads the next page of jobs from `query`. Sets `*page` to NULL after the last page.
///
/// They come by rule, and then in the order of their keys' facts. A rule comes after those that
/// output what it reads. The first call finds the jobs of all pages, and the later ones return them
/// as they were then.
/// @param query Query opened with `facts_query_jobs` or `facts_query_job_details`.
/// @param max_rows Maximum number of rows to return in this page.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] page Receives the new page (caller frees with `facts_job_page_free`), or NULL.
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
pub extern "C" fn facts_query_next_jobs(
    query: FactsQuery,
    max_rows: u32,
    cancel: FactsCancel,
    page: Option<&mut MaybeUninit<*mut FactsJobPage>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let request = (query, max_rows, cancel);
    next_page(
        "facts_query_next_jobs",
        request,
        (page, "`page` is NULL"),
        error,
    )
}

/// @brief Counts the jobs of a page.
/// @param page Page to read.
/// @param[out] count Receives their number.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_job_page_count(
    page: Option<&FactsJobPage>,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    count_items(page.map(|page| &page.0), count)
}

/// @brief Returns the facts and keys that the jobs of a page name. Read them as those of
/// `facts_query_next`.
/// @param page Page to read.
/// @param[out] facts Receives the facts. They belong to `page` and are freed with it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_job_page_facts(
    page: Option<&FactsJobPage>,
    facts: Option<&mut MaybeUninit<*const FactsData>>,
) -> FactsErrorCode {
    get_facts(page.map(|page| &page.0), facts)
}

/// @brief Frees a page of jobs and its facts. Passing NULL does nothing.
/// @param page Page to free, or NULL.
///
/// # Safety
/// `page` must be NULL or a live pointer returned by `facts_query_next_jobs`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_job_page_free(page: *mut FactsJobPage) {
    // SAFETY: forwarded from caller.
    unsafe { free(page) }
}

/// @brief Reads a job. Its texts stay valid until `page` is freed.
/// @param page Page to read.
/// @param index Which one, less than `facts_job_page_count`.
/// @param[out] job Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_job(
    page: Option<&FactsJobPage>,
    index: u32,
    job: Option<&mut MaybeUninit<FactsJob>>,
) -> FactsErrorCode {
    get(page.map(|page| &page.0), job, "`job` is NULL", |page| {
        page.job(index)
    })
}

/// @brief Reads what a job would read now and its latest attempt did not.
/// @param page Page to read.
/// @param job Which one, less than `facts_job_page_count`.
/// @param index Which one, less than `change_count`.
/// @param[out] change Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `job` or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_job_change(
    page: Option<&FactsJobPage>,
    job: u32,
    index: u32,
    change: Option<&mut MaybeUninit<FactsInputChange>>,
) -> FactsErrorCode {
    get(
        page.map(|page| &page.0),
        change,
        "`change` is NULL",
        |page| page.change(job, index),
    )
}

/// @brief Reads which input of a job lacks something.
/// @param page Page to read.
/// @param job Which one, less than `facts_job_page_count`.
/// @param index Which one, less than `missing_input_count`.
/// @param[out] input Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `job` or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_missing_input(
    page: Option<&FactsJobPage>,
    job: u32,
    index: u32,
    input: Option<&mut MaybeUninit<FactsMissingInput>>,
) -> FactsErrorCode {
    get(page.map(|page| &page.0), input, "`input` is NULL", |page| {
        page.missing_input(job, index)
    })
}

/// @brief Finds a fact that an input of a job has no match for. It has only its key.
/// @param page Page to read.
/// @param job Which one, less than `facts_job_page_count`.
/// @param missing_input Which one, less than `missing_input_count`.
/// @param index Which one, less than `fact_without_match_count`.
/// @param[out] fact Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `job` or `missing_input` or `index` is
/// out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_fact_without_match(
    page: Option<&FactsJobPage>,
    job: u32,
    missing_input: u32,
    index: u32,
    fact: Option<&mut MaybeUninit<FactsRow>>,
) -> FactsErrorCode {
    get(page.map(|page| &page.0), fact, "`fact` is NULL", |page| {
        page.fact_without_match(job, missing_input, index)
    })
}

/// @brief Reads one of the jobs that output what a job reads, and that must or may run first.
/// @param page Page to read.
/// @param job Which one, less than `facts_job_page_count`.
/// @param index Which one, less than `job_above_count`.
/// @param[out] above Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `job` or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_job_above(
    page: Option<&FactsJobPage>,
    job: u32,
    index: u32,
    above: Option<&mut MaybeUninit<FactsJobReference>>,
) -> FactsErrorCode {
    get(page.map(|page| &page.0), above, "`above` is NULL", |page| {
        page.job_above(job, index)
    })
}

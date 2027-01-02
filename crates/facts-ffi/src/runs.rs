//! Runs, and the chunks of jobs that they claim.

use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use facts_core::{
    Chunk, ChunkCounts, Closure, Direction, FailedJobs, FrontierOptions, JobCounts, PropertyType,
    RuleId, Schema, WrittenFiles,
};

use crate::batch::FactsBatch;
use crate::data::FactsData;
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{
    CHUNKS, CLOSED_CHUNK, CLOSED_FRONTIER, CLOSED_RUN, ChunkHandle, EngineHandle, EngineState,
    FRONTIERS, FactsCancel, FactsChunk, FactsFrontier, FactsPartition, FactsRun, FrontierHandle,
    Gate, NO_CANCEL, PartitionChild, RUNS, RunHandle, RunState, get_chunk, get_frontier,
    get_partition, get_run, lock, lock_recover,
};
use crate::rules::FactsBlockingJobs;
use crate::types::{FactsAttemptId, FactsRuleId, FactsRunId, now, read_enum, text_as_str};

/// Which failed jobs a frontier leaves out. A job has failed if its latest attempt did, and nothing that it
/// depends on changed since.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsFailedJobs {
    /// Those that were tried in this run, which also leaves out the rejected and cancelled ones.
    FactsExcludeFailedInRun = 0,
    /// Those of earlier runs too.
    FactsExcludeAllFailed = 1,
    /// None, so a run can try a job again in another frontier.
    FactsIncludeFailed = 2,
}

impl TryFrom<u32> for FactsFailedJobs {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::FactsExcludeFailedInRun),
            1 => Ok(Self::FactsExcludeAllFailed),
            2 => Ok(Self::FactsIncludeFailed),
            _ => Err("Unknown `failed_jobs` value"),
        }
    }
}

impl From<FactsFailedJobs> for FailedJobs {
    fn from(failed_jobs: FactsFailedJobs) -> Self {
        match failed_jobs {
            FactsFailedJobs::FactsExcludeFailedInRun => Self::ExcludeFailedInRun,
            FactsFailedJobs::FactsExcludeAllFailed => Self::ExcludeAllFailed,
            FactsFailedJobs::FactsIncludeFailed => Self::Include,
        }
    }
}

/// Where a closure goes from its facts.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsDirection {
    /// To what is made from them.
    FactsDownstream = 1,
    /// To what they were made from.
    FactsUpstream = 2,
}

impl TryFrom<u32> for FactsDirection {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::FactsDownstream),
            2 => Ok(Self::FactsUpstream),
            _ => Err("Unknown `direction` value"),
        }
    }
}

impl From<FactsDirection> for Direction {
    fn from(direction: FactsDirection) -> Self {
        match direction {
            FactsDirection::FactsDownstream => Self::Downstream,
            FactsDirection::FactsUpstream => Self::Upstream,
        }
    }
}

/// Everything that is reachable from some facts in one direction.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsClosure<'a> {
    /// The keys of the facts where it starts. Must not be NULL. Those that never existed are ignored.
    pub start_keys: Option<&'a FactsBatch>,
    pub direction: MaybeUninit<FactsDirection>,
}

/// Which jobs of a rule `facts_frontier_open` returns.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsFrontierOptions<'a> {
    /// Leaves out the jobs outside it, also from the counts. They can still block those in it. NULL for
    /// all jobs.
    pub closure: Option<&'a FactsClosure<'a>>,
    /// Which unfinished jobs to wait for, besides those that the rule declares. Any combination of its
    /// flags. `FACTS_BLOCKING_OF_CURRENT_FACTS` is what NULL options have.
    pub blocked_by: MaybeUninit<FactsBlockingJobs>,
    pub failed_jobs: MaybeUninit<FactsFailedJobs>,
}

impl<'a> FactsClosure<'a> {
    /// # Safety
    /// The fields must be initialized, but with any number.
    unsafe fn read(&self) -> Result<Closure<'a>, Failure> {
        let start_keys = self
            .start_keys
            .ok_or_else(|| Failure::invalid_argument("`start_keys` is NULL"))?;
        Ok(Closure {
            start_keys: &start_keys.inner,
            // SAFETY: forwarded from caller.
            direction: unsafe { read_enum(&self.direction) }?.into(),
        })
    }
}

impl<'a> FactsFrontierOptions<'a> {
    /// # Safety
    /// The fields must be initialized, but with any number.
    unsafe fn read(&self) -> Result<FrontierOptions<'a>, Failure> {
        Ok(FrontierOptions {
            closure: self
                .closure
                // SAFETY: forwarded from caller.
                .map(|closure| unsafe { closure.read() })
                .transpose()?,
            // SAFETY: forwarded from caller.
            blocked_by: unsafe { FactsBlockingJobs::read(self.blocked_by) }?,
            // SAFETY: forwarded from caller.
            failed_jobs: unsafe { read_enum(&self.failed_jobs) }?.into(),
        })
    }
}

/// How many jobs of a rule were in each state when its frontier was opened.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsJobCounts {
    /// Can be claimed.
    pub to_run: u32,
    /// Read something that has a new version from this run, but nothing that they depend on changed.
    pub unchanged: u32,
    /// Wait for a job that must run first, or for a fact that a required lookup does not find.
    pub blocked: u32,
    /// A lookup finds several facts for them. `facts_frontier_claim` saves these jobs as failed.
    pub several_found: u32,
    /// Must run, but were left out by `FactsFailedJobs`.
    pub failed_before: u32,
    pub up_to_date: u32,
}

impl From<JobCounts> for FactsJobCounts {
    fn from(counts: JobCounts) -> Self {
        Self {
            to_run: counts.to_run,
            unchanged: counts.unchanged,
            blocked: counts.blocked,
            several_found: counts.several_found,
            failed_before: counts.failed_before,
            up_to_date: counts.up_to_date,
        }
    }
}

/// How the jobs of a chunk ended.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsChunkCounts {
    pub accepted: u32,
    /// Depend on something that changed while they ran. Their results were not saved. A new frontier has
    /// them again, unless they were retracted or what they depend on changed back.
    pub rejected: u32,
    pub failed: u32,
    pub cancelled: u32,
}

impl From<ChunkCounts> for FactsChunkCounts {
    fn from(counts: ChunkCounts) -> Self {
        Self {
            accepted: counts.accepted,
            rejected: counts.rejected,
            failed: counts.failed,
            cancelled: counts.cancelled,
        }
    }
}

/// @brief Starts a run in a partition. A partition has at most one open run. If the process of that one
/// died, it is saved as interrupted, and its jobs can be claimed again.
/// @param partition Open partition handle.
/// @param[out] run Receives the new run handle. Close it with `facts_run_close`.
/// @param[out] id Receives the id of the run in the database.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid, or it or its engine was closed.
/// @retval FACTS_ERROR_NEEDS_MIGRATION `facts_migrate` has not been called yet.
/// @retval FACTS_ERROR_NEEDS_FILES_FOLDER The files folder is missing. `detail` holds its path.
/// @retval FACTS_ERROR_RUN_ALREADY_OPEN The partition has an open run. Sets
/// `data.run_already_open`.
/// @retval FACTS_ERROR_ENGINE_FILE The lock file of the partition could not be used. `detail` holds its
/// path.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_run_start(
    partition: FactsPartition,
    run: Option<&mut MaybeUninit<FactsRun>>,
    id: Option<&mut MaybeUninit<FactsRunId>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let run_out = run.ok_or_else(|| Failure::invalid_argument("`run` is NULL"))?;
        let id_out = id.ok_or_else(|| Failure::invalid_argument("`id` is NULL"))?;
        let handle = get_partition(partition)?;
        handle.run("facts_run_start", NO_CANCEL, |stopped| {
            // Stays locked until the run is in both lists.
            let mut state = handle.engine.lock_state(stopped)?;
            let run_id = state.engine_mut()?.start_run(handle.partition_id, now()?)?;
            let id = lock(&RUNS)?.insert(Arc::new(RunHandle {
                partition: Arc::clone(&handle),
                run_id,
                gate: Gate::new(),
                state: Mutex::new(RunState::default()),
            }))?;
            state.runs.push(PartitionChild {
                id,
                partition: partition.id,
            });
            run_out.write(FactsRun { id });
            id_out.write(run_id.into());
            Ok(())
        })
    })
}

/// @brief Ends a run as finished, also if some of its jobs failed. It must have no open chunk. The
/// handle must still be closed, but nothing else can use it.
/// @param run Open run handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_OUT_OF_ORDER The run has an open chunk or was already finished.
/// @retval FACTS_ERROR_INVALID_HANDLE `run` is invalid, or it or a parent was closed.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_run_finish(
    run: FactsRun,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let handle = get_run(run)?;
        handle.run("facts_run_finish", NO_CANCEL, |stopped| {
            let mut state = handle.partition.engine.lock_state(stopped)?;
            state.engine_mut()?.finish_run(handle.run_id, now()?)?;
            lock(&handle.state)?.finished = true;
            Ok(())
        })
    })
}

/// @brief Closes a run handle, its frontiers and its chunk. The run counts as cancelled if it was not
/// finished. Calls that still use it are stopped, as by `facts_close`.
/// @param run Run handle to close.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_CALLS_RUNNING Calls were still running. The run is closed anyway.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `run` is invalid, closed, or a parent was closed.
/// @retval FACTS_ERROR_DATABASE The run could not be cancelled, because of a SQLite error. Sets
/// `data.database`. The handle is closed anyway, as with the next two, and the next run saves this one as
/// interrupted.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata is damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_run_close(
    run: FactsRun,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        // Recover poisoned mutexes so closing a child of a poisoned engine still cleans up its handles.
        let handle = lock_recover(&RUNS)
            .get(run.id)
            .ok_or_else(|| Failure::invalid_handle(CLOSED_RUN))?;
        if handle.partition.is_closed() {
            return Err(Failure::invalid_handle(CLOSED_RUN));
        }
        // Every call on a frontier or chunk of the run passes this gate too.
        let stopped = handle
            .gate
            .close()
            .ok_or_else(|| Failure::invalid_handle(CLOSED_RUN))?;
        handle.gate.wait_until_idle();

        let engine = &handle.partition.engine;
        let ended = {
            let mut state = lock_recover(&engine.state);
            // Its partition or engine may have been closed at the same moment, and closed the run.
            match state.runs.iter().position(|child| child.id == run.id) {
                Some(index) => {
                    state.runs.swap_remove(index);
                    close_run(engine, &mut state, run.id)
                }
                None => Err(Failure::invalid_handle(CLOSED_RUN)),
            }
        };
        stopped.refuse("Calls were still running when their run was closed")?;
        ended
    })
}

/// Closes the runs of a partition that is being closed, or of all of them. Returns the first error,
/// but closes all.
pub(crate) fn close_runs(
    engine: &EngineHandle,
    state: &mut EngineState,
    partition: Option<u64>,
) -> Result<(), Failure> {
    let runs: Vec<_> = state
        .runs
        .extract_if(.., |run| partition.is_none_or(|id| run.partition == id))
        .collect();
    runs.into_iter()
        .map(|run| close_run(engine, state, run.id))
        .fold(Ok(()), Result::and)
}

/// Removes the handles of a run that no call uses, and cancels it if it was not finished.
fn close_run(engine: &EngineHandle, state: &mut EngineState, id: u64) -> Result<(), Failure> {
    let run = lock_recover(&RUNS)
        .remove(id)
        .ok_or_else(|| Failure::internal("an open run has no handle".to_owned()))?;
    drop(run.gate.close());
    let children = std::mem::take(&mut *lock_recover(&run.state));
    for frontier in children.frontiers {
        if let Some(frontier) = lock_recover(&FRONTIERS).remove(frontier) {
            drop(frontier.gate.close());
        }
    }
    if let Some(chunk) = children.chunk {
        let _ = lock_recover(&CHUNKS).remove(chunk);
    }
    // After a panic nothing is known about the engine. So it is dropped, which releases the locks of
    // its runs and leaves the database as after a crash of the whole program.
    if engine.poisoned.load(Ordering::Acquire) {
        state.engine = None;
        return Ok(());
    }
    if children.finished {
        return Ok(());
    }
    guard::call_engine(engine, || {
        state.engine_mut()?.cancel_run(run.run_id, now()?)?;
        Ok(())
    })
}

/// @brief Finds the jobs of a rule that must run now. The last chunk of the run must have ended.
/// @param run Open run handle.
/// @param rule Rule id.
/// @param options Which jobs to return, or NULL for the defaults. Read during the call only.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] frontier Receives the new frontier handle. Close it with `facts_frontier_close`.
/// @param[out] counts Receives how many jobs are in each state.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or an option is unknown.
/// @retval FACTS_ERROR_INVALID_VALUE `rule` is unknown, or a start key of the closure is not one of a fact.
/// @retval FACTS_ERROR_OUT_OF_ORDER The run was already finished, or still has an open chunk.
/// @retval FACTS_ERROR_INVALID_HANDLE `run` or `cancel` is invalid, or `run` or a parent was closed.
/// @retval FACTS_ERROR_NEEDS_FILES_FOLDER The jobs can write files, but the files folder has disappeared.
/// `detail` holds its path.
/// @retval FACTS_ERROR_ENGINE_FILE The files folder could not be created. `detail` holds the path.
/// @retval FACTS_ERROR_CANCELLED The call was cancelled.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata or rows are damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_frontier_open(
    run: FactsRun,
    rule: FactsRuleId,
    options: Option<&FactsFrontierOptions<'_>>,
    cancel: FactsCancel,
    frontier: Option<&mut MaybeUninit<FactsFrontier>>,
    counts: Option<&mut MaybeUninit<FactsJobCounts>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let frontier_out =
            frontier.ok_or_else(|| Failure::invalid_argument("`frontier` is NULL"))?;
        let counts_out = counts.ok_or_else(|| Failure::invalid_argument("`counts` is NULL"))?;
        let options = match options {
            // SAFETY: C callers pass initialized options.
            Some(options) => unsafe { options.read() }?,
            None => FrontierOptions::default(),
        };
        let handle = get_run(run)?;
        handle.run("facts_frontier_open", cancel, |stopped| {
            let mut state = handle.partition.engine.lock_state(stopped)?;
            let engine = state.engine_mut()?;
            let frontier = engine.frontier(handle.run_id, rule.into(), &options, stopped)?;
            let counts = frontier.counts();
            // Now, so that creating a file does not wait for the database.
            let can_write_files =
                !frontier.is_empty() && outputs_files(engine.schema(), frontier.rule());
            let files_folder = if can_write_files {
                Some(engine.prepare_files_folder()?)
            } else {
                None
            };

            let id = lock(&FRONTIERS)?.insert(Arc::new(FrontierHandle {
                run: Arc::clone(&handle),
                gate: Gate::new(),
                files_folder,
                state: Mutex::new(frontier),
            }))?;
            lock(&handle.state)?.frontiers.push(id);
            frontier_out.write(FactsFrontier { id });
            counts_out.write(counts.into());
            Ok(())
        })
    })
}

/// @brief Claims the next jobs of a frontier. The run must have no other open chunk.
/// @param frontier Open frontier handle.
/// @param max_jobs Maximum number of jobs to claim.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] chunk Receives the new chunk handle, or id 0 if no work is left. End it with
/// `facts_chunk_finish`.
/// @param[out] data Receives what the jobs read (caller frees with `facts_data_free`), or NULL if no
/// work is left.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_VALUE `max_jobs` is 0.
/// @retval FACTS_ERROR_OUT_OF_ORDER The run has an open chunk or was already finished.
/// @retval FACTS_ERROR_INVALID_HANDLE `frontier` or `cancel` is invalid, or `frontier` or a parent
/// was closed.
/// @retval FACTS_ERROR_CANCELLED The call was cancelled. Nothing was claimed.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata or rows are damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_frontier_claim(
    frontier: FactsFrontier,
    max_jobs: u32,
    cancel: FactsCancel,
    chunk: Option<&mut MaybeUninit<FactsChunk>>,
    data: Option<&mut MaybeUninit<*mut FactsData>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let chunk_out = chunk.ok_or_else(|| Failure::invalid_argument("`chunk` is NULL"))?;
        let data_out = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        let handle = get_frontier(frontier)?;
        handle.run("facts_frontier_claim", cancel, |stopped| {
            let mut frontier = lock(&handle.state)?;
            let partition = &handle.run.partition;
            let mut state = partition.engine.lock_state(stopped)?;
            let engine = state.engine_mut()?;
            let Some(chunk) = engine.claim(&mut frontier, max_jobs, now()?, stopped)? else {
                chunk_out.write(FactsChunk { id: 0 });
                data_out.write(std::ptr::null_mut());
                return Ok(());
            };

            let rule = engine
                .schema()
                .rule(frontier.rule())
                .ok_or_else(|| Failure::internal("a claimed rule is unknown".to_owned()))?;
            let data = Box::new(FactsData::from_chunk(
                &chunk,
                (frontier.rule(), rule),
                partition.folders.clone(),
                Arc::clone(&partition.engine),
            )?);
            let id = lock(&CHUNKS)?.insert(Arc::new(ChunkHandle {
                run: Arc::clone(&handle.run),
                files_folder: handle.files_folder.clone(),
                state: Mutex::new(Some(chunk)),
            }))?;
            lock(&handle.run.state)?.chunk = Some(id);
            chunk_out.write(FactsChunk { id });
            data_out.write(Box::into_raw(data));
            Ok(())
        })
    })
}

/// @brief Closes a frontier handle. A chunk claimed from it stays open. Calls that still use the
/// frontier are stopped, as by `facts_close`.
/// @param frontier Frontier handle to close.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_CALLS_RUNNING Calls were still running. The frontier is closed anyway.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `frontier` is invalid, closed, or a parent was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_frontier_close(
    frontier: FactsFrontier,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        // Recover poisoned mutexes so closing a child of a poisoned engine still cleans up its handle.
        let handle = lock_recover(&FRONTIERS)
            .get(frontier.id)
            .ok_or_else(|| Failure::invalid_handle(CLOSED_FRONTIER))?;
        if handle.run.is_closed() {
            return Err(Failure::invalid_handle(CLOSED_FRONTIER));
        }
        let stopped = handle
            .gate
            .close()
            .ok_or_else(|| Failure::invalid_handle(CLOSED_FRONTIER))?;
        handle.gate.wait_until_idle();

        lock_recover(&handle.run.state)
            .frontiers
            .retain(|&id| id != frontier.id);
        let _ = lock_recover(&FRONTIERS).remove(frontier.id);
        stopped.refuse("Calls were still running when their frontier was closed")
    })
}

/// @brief Records the whole result of a job, which `facts_chunk_finish` saves. The first result or
/// failure of a job is final. This waits for the database only while the chunk is being finished.
/// @param chunk Open chunk handle.
/// @param attempt Attempt of the job, from `facts_job_attempt`.
/// @param facts Facts of the kinds that the rule outputs, as many of each as it declares. Copied.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_VALUE The facts are not a result of the rule, have a file that was not
/// created for the job, or `attempt` is not in the chunk.
/// @retval FACTS_ERROR_OUT_OF_ORDER The job already has a result or a failure.
/// @retval FACTS_ERROR_INVALID_HANDLE `chunk` is invalid or ended, or a parent was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_complete(
    chunk: FactsChunk,
    attempt: FactsAttemptId,
    facts: Option<&FactsBatch>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let facts = facts.ok_or_else(|| Failure::invalid_argument("`facts` is NULL"))?;
        get_chunk(chunk)?.run("facts_complete", |chunk, _stopped| {
            require_chunk(chunk)?.complete(attempt.into(), &facts.inner)?;
            Ok(())
        })
    })
}

/// @brief Records that a job failed. The first result or failure of a job is final. This waits for
/// the database only while the chunk is being finished.
/// @param chunk Open chunk handle.
/// @param attempt Attempt of the job, from `facts_job_attempt`.
/// @param message What went wrong, as UTF-8.
/// @param details More about it, such as a stack trace, as UTF-8. Can be empty.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL, or a text is invalid UTF-8.
/// @retval FACTS_ERROR_INVALID_VALUE `attempt` is not in the chunk.
/// @retval FACTS_ERROR_OUT_OF_ORDER The job already has a result or a failure.
/// @retval FACTS_ERROR_INVALID_HANDLE `chunk` is invalid or ended, or a parent was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_fail(
    chunk: FactsChunk,
    attempt: FactsAttemptId,
    message: FactsText,
    details: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let message = unsafe {
            text_as_str(
                message,
                "`message.data` is NULL",
                "`message` is not valid UTF-8",
            )
        }?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let details = unsafe {
            text_as_str(
                details,
                "`details.data` is NULL",
                "`details` is not valid UTF-8",
            )
        }?;
        get_chunk(chunk)?.run("facts_fail", |chunk, _stopped| {
            require_chunk(chunk)?.fail(attempt.into(), message, details)?;
            Ok(())
        })
    })
}

/// @brief Saves what was recorded about the jobs of a chunk, except the results of rejected jobs, and
/// closes its handle. If this fails, nothing was saved and the chunk stays open, so that the host can
/// try again.
/// @param chunk Open chunk handle.
/// @param cancelled Whether jobs without a result or failure count as cancelled. If false, they fail.
/// @param[out] counts Receives how many jobs ended in each way.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `chunk` is invalid or ended, or a parent was closed.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata or rows are damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_chunk_finish(
    chunk: FactsChunk,
    cancelled: bool,
    counts: Option<&mut MaybeUninit<FactsChunkCounts>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let counts_out = counts.ok_or_else(|| Failure::invalid_argument("`counts` is NULL"))?;
        let handle = get_chunk(chunk)?;
        handle.run("facts_chunk_finish", |state, stopped| {
            let run = &handle.run;
            let counts = run
                .partition
                .engine
                .lock_state(stopped)?
                .engine_mut()?
                .finish_chunk(require_chunk(state)?, cancelled, now()?)?;
            *state = None;
            lock(&run.state)?.chunk = None;
            let _ = lock(&CHUNKS)?.remove(chunk.id);
            counts_out.write(counts.into());
            Ok(())
        })
    })
}

/// Whether a kind that the rule outputs has a file.
fn outputs_files(schema: &Schema, rule: RuleId) -> bool {
    let outputs = schema.rule(rule).map_or(&[][..], |rule| &rule.outputs);
    outputs
        .iter()
        .filter_map(|output| schema.kind(output.kind))
        .flat_map(|kind| &kind.properties)
        .any(|property| property.property_type == PropertyType::File)
}

/// Adds a file of a job for the C function `name`.
pub(crate) fn add_job_file(
    chunk: FactsChunk,
    attempt: FactsAttemptId,
    name: &'static str,
    cancel: FactsCancel,
    add: impl FnOnce(&Arc<WrittenFiles>, &AtomicBool) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let handle = get_chunk(chunk)?;
    let run = &handle.run;
    run.run(name, cancel, |stopped| {
        let folder = handle.files_folder.as_ref().ok_or_else(|| {
            Failure::out_of_order("the rule of the job outputs no kind with a file".to_owned())
        })?;
        let files = require_chunk(&mut *lock(&handle.state)?)?.job_files(folder, attempt.into())?;
        // Others can use the chunk and the engine meanwhile.
        add(&files, stopped)
    })
}

fn require_chunk(chunk: &mut Option<Chunk>) -> Result<&mut Chunk, Failure> {
    chunk
        .as_mut()
        .ok_or_else(|| Failure::invalid_handle(CLOSED_CHUNK))
}

//! Reading manual entries, collisions and changed files.

use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use facts_core::{
    ChangedFile, Collision, FileCheck, FileHashing, FileProblem, JobReference, OutdatedManualEntry,
    StoredFile, StoredManualEntry,
};

use crate::data::{FactsData, FactsRow, count_of};
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::handles::{FactsCancel, FactsQuery, PartitionHandle};
use crate::pages::{
    KindQuery, Listed, NO_ROW, Queried, QueryPage, Read, count_items, free, get, get_facts,
    item_at, next_page, optional_row, row_of,
};
use crate::types::{FactsFileValue, FactsRuleId, FactsTimestamp, bytes_to_facts_text};

/// A fact that the user entered.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsManualEntry {
    /// Has only the key if the entry is a retraction.
    pub fact: FactsRow,
    /// The entry says that there is no such fact.
    pub is_retraction: bool,
    /// Empty if there is none.
    pub note: FactsText,
    pub entered_at: FactsTimestamp,
}

/// A manual entry whose jobs now output something else than when it was entered.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsOutdatedManualEntry {
    pub entry: FactsManualEntry,
    /// Whether a job output the fact when it was entered.
    pub has_then: bool,
    /// What the job output then. Row 0 of row set 0 if there was none.
    pub then: FactsRow,
    /// Whether a job outputs the fact now.
    pub has_now: bool,
    /// What the job outputs now. Row 0 of row set 0 if there is none.
    pub now: FactsRow,
}

/// A fact that several jobs output.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsCollision {
    /// Has only the key of the fact.
    pub key: FactsRow,
    /// At least 2.
    pub candidate_count: u32,
    /// Whether the candidates have different values.
    pub differs: bool,
    /// Whether the user entered the fact, so that none of the candidates counts.
    pub has_manual_entry: bool,
}

/// What one job says that a fact is.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsCandidate {
    pub rule: FactsRuleId,
    /// Whether the rule has an anchor.
    pub has_key: bool,
    /// Has only the key of the anchor fact of the job. Row 0 of row set 0 if the rule has none.
    pub key: FactsRow,
    pub fact: FactsRow,
}

/// What is wrong with a file.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsFileProblem {
    FactsFileMissing = 1,
    /// Its content is not what was recorded.
    FactsFileChanged = 2,
    /// It could not be read, or its input folder is not configured.
    FactsFileCannotRead = 3,
}

impl From<FileProblem> for FactsFileProblem {
    fn from(problem: FileProblem) -> Self {
        match problem {
            FileProblem::Missing => Self::FactsFileMissing,
            FileProblem::Changed => Self::FactsFileChanged,
            FileProblem::CannotRead => Self::FactsFileCannotRead,
        }
    }
}

/// A file of a current fact that is not as it was recorded.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsChangedFile {
    /// What was recorded.
    pub file: FactsFileValue,
    pub problem: FactsFileProblem,
    /// Whether a job wrote the file.
    pub has_job: bool,
    /// The rule of the job. 0 if there is none.
    pub rule: FactsRuleId,
    /// Whether the rule has an anchor.
    pub has_key: bool,
    /// Has only the key of the anchor fact of the job. Row 0 of row set 0 if there is none.
    pub key: FactsRow,
}

/// A page of manual entries, owned by the caller and freed with `facts_manual_entry_page_free`. It
/// can be read until its engine is closed, as `FactsData`.
pub struct FactsManualEntryPage(Listed<StoredManualEntry>);

impl std::fmt::Debug for FactsManualEntryPage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FactsManualEntryPage")
            .finish_non_exhaustive()
    }
}

/// A page of outdated manual entries, owned by the caller and freed with
/// `facts_outdated_manual_entry_page_free`. It can be read until its engine is closed, as
/// `FactsData`.
pub struct FactsOutdatedManualEntryPage(Listed<OutdatedManualEntry>);

impl std::fmt::Debug for FactsOutdatedManualEntryPage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FactsOutdatedManualEntryPage")
            .finish_non_exhaustive()
    }
}

/// A page of collisions, owned by the caller and freed with `facts_collision_page_free`. It can be
/// read until its engine is closed, as `FactsData`.
pub struct FactsCollisionPage(Listed<Collision, Vec<JobReference>>);

impl std::fmt::Debug for FactsCollisionPage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FactsCollisionPage")
            .finish_non_exhaustive()
    }
}

/// How far a check of files is. A file that several facts have counts once.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsFileCheckProgress {
    pub checked_count: u32,
    /// How many files there were before the first one was checked, or 0 if `count_files` of the options
    /// is false. Facts that are saved meanwhile can make `checked_count` end above or below it.
    pub total_count: u32,
}

/// A page of changed files, owned by the caller and freed with `facts_changed_file_page_free`. It can
/// be read until its engine is closed, as `FactsData`.
pub struct FactsChangedFilePage(Listed<ReportedFile, FactsFileCheckProgress>);

impl std::fmt::Debug for FactsChangedFilePage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FactsChangedFilePage")
            .finish_non_exhaustive()
    }
}

/// The row set of what the jobs of outdated entries output.
const JOBS_FACTS: u32 = 1;
/// The row set of the facts of candidates.
const CANDIDATE_FACTS: u32 = 1;
/// The first row set with the keys of candidates' jobs.
const JOB_KEYS: u32 = 2;
/// The first row set with the keys of the jobs of changed files.
const FILE_JOB_KEYS: u32 = 0;

pub(crate) struct ReportedFile {
    file: StoredFile,
    full_path: String,
    problem: FileProblem,
    job: Option<JobReference>,
}

impl From<ChangedFile> for ReportedFile {
    fn from(changed: ChangedFile) -> Self {
        Self {
            file: changed.file,
            full_path: changed.full_path.to_string_lossy().into_owned(),
            problem: changed.problem,
            job: changed.job,
        }
    }
}

#[derive(Debug)]
pub(crate) struct ChangedFilesQuery {
    hashing: FileHashing,
    /// Whether the files must still be counted.
    count_files: bool,
    total_count: u32,
    check: FileCheck,
}

impl ChangedFilesQuery {
    pub(crate) fn new(hashing: FileHashing, count_files: bool) -> Self {
        Self {
            hashing,
            count_files,
            total_count: 0,
            check: FileCheck::default(),
        }
    }
}

impl QueryPage for FactsManualEntryPage {
    type Query = KindQuery;
    const WRONG_QUERY: &'static str = "`query` does not read manual entries";

    fn query_of(queried: &mut Queried) -> Option<&mut KindQuery> {
        if let Queried::ManualEntries(query) = queried {
            Some(query)
        } else {
            None
        }
    }

    fn read(
        query: &mut KindQuery,
        partition: &PartitionHandle,
        max_rows: u32,
        stopped: &Arc<AtomicBool>,
    ) -> Result<Read<Self>, Failure> {
        let page = partition
            .engine
            .lock_state(stopped)?
            .engine_mut()?
            .manual_entries(
                partition.partition_id,
                query.kind,
                query.filter.as_ref(),
                query.after,
                max_rows,
                stopped,
            )?;
        let row_sets = vec![(query.kind, page.facts)];
        let read = Read {
            page: Self(Listed::new(partition, row_sets, page.entries, ())?),
            is_last: page.next_after.is_none(),
        };
        query.after = page.next_after;
        Ok(read)
    }

    fn is_empty(&self) -> bool {
        self.0.items.is_empty()
    }
}

impl QueryPage for FactsOutdatedManualEntryPage {
    type Query = KindQuery;
    const WRONG_QUERY: &'static str = "`query` does not read outdated manual entries";

    fn query_of(queried: &mut Queried) -> Option<&mut KindQuery> {
        if let Queried::OutdatedManualEntries(query) = queried {
            Some(query)
        } else {
            None
        }
    }

    fn read(
        query: &mut KindQuery,
        partition: &PartitionHandle,
        max_rows: u32,
        stopped: &Arc<AtomicBool>,
    ) -> Result<Read<Self>, Failure> {
        let page = partition
            .engine
            .lock_state(stopped)?
            .engine_mut()?
            .outdated_manual_entries(
                partition.partition_id,
                query.kind,
                query.filter.as_ref(),
                query.after,
                max_rows,
                stopped,
            )?;
        let row_sets = vec![(query.kind, page.facts), (query.kind, page.jobs_facts)];
        let read = Read {
            page: Self(Listed::new(partition, row_sets, page.entries, ())?),
            is_last: page.next_after.is_none(),
        };
        query.after = page.next_after;
        Ok(read)
    }

    fn is_empty(&self) -> bool {
        self.0.items.is_empty()
    }
}

impl QueryPage for FactsCollisionPage {
    type Query = KindQuery;
    const WRONG_QUERY: &'static str = "`query` does not read collisions";

    fn query_of(queried: &mut Queried) -> Option<&mut KindQuery> {
        if let Queried::Collisions(query) = queried {
            Some(query)
        } else {
            None
        }
    }

    fn read(
        query: &mut KindQuery,
        partition: &PartitionHandle,
        max_rows: u32,
        stopped: &Arc<AtomicBool>,
    ) -> Result<Read<Self>, Failure> {
        let page = partition
            .engine
            .lock_state(stopped)?
            .engine_mut()?
            .collisions(
                partition.partition_id,
                query.kind,
                query.filter.as_ref(),
                query.after,
                max_rows,
                stopped,
            )?;
        let mut row_sets = vec![(query.kind, page.keys), (query.kind, page.facts)];
        row_sets.extend(page.job_keys);
        let read = Read {
            page: Self(Listed::new(
                partition,
                row_sets,
                page.collisions,
                page.candidates,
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

impl QueryPage for FactsChangedFilePage {
    type Query = ChangedFilesQuery;
    const WRONG_QUERY: &'static str = "`query` does not read changed files";

    fn query_of(queried: &mut Queried) -> Option<&mut ChangedFilesQuery> {
        if let Queried::ChangedFiles(query) = queried {
            Some(query)
        } else {
            None
        }
    }

    fn read(
        query: &mut ChangedFilesQuery,
        partition: &PartitionHandle,
        max_rows: u32,
        stopped: &Arc<AtomicBool>,
    ) -> Result<Read<Self>, Failure> {
        let engine = &partition.engine;
        let id = partition.partition_id;
        if query.count_files {
            let mut state = engine.lock_state(stopped)?;
            query.total_count = state.engine_mut()?.count_recorded_files(id, stopped)?;
            query.count_files = false;
        }
        let checked_before = query.check.checked_count();
        loop {
            let recorded = engine.lock_state(stopped)?.engine_mut()?.recorded_files(
                id,
                &query.check,
                max_rows,
                stopped,
            )?;
            // Others can use the engine meanwhile.
            let checked = recorded.check(&partition.folders.input, query.hashing, stopped)?;
            let changed = engine.lock_state(stopped)?.engine_mut()?.changed_files(
                id,
                &mut query.check,
                checked,
                stopped,
            )?;
            let progress = FactsFileCheckProgress {
                checked_count: query.check.checked_count(),
                total_count: query.total_count,
            };
            // Most kinds have no files.
            if changed.is_last || progress.checked_count != checked_before {
                let files = changed.files.into_iter().map(ReportedFile::from).collect();
                return Ok(Read {
                    page: Self(Listed::new(partition, changed.job_keys, files, progress)?),
                    is_last: changed.is_last,
                });
            }
        }
    }

    fn is_empty(&self) -> bool {
        // Its progress counts too.
        false
    }
}

impl Listed<StoredManualEntry> {
    fn manual_entry(&self, index: u32) -> Result<FactsManualEntry, Failure> {
        Ok(describe_entry(self.item(index)?, index))
    }
}

impl Listed<OutdatedManualEntry> {
    fn outdated_manual_entry(&self, index: u32) -> Result<FactsOutdatedManualEntry, Failure> {
        let OutdatedManualEntry { entry, then, now } = self.item(index)?;
        let jobs_row = |row: &Option<usize>| row.map_or(Ok(NO_ROW), |row| row_of(JOBS_FACTS, row));
        Ok(FactsOutdatedManualEntry {
            entry: describe_entry(entry, index),
            has_then: then.is_some(),
            then: jobs_row(then)?,
            has_now: now.is_some(),
            now: jobs_row(now)?,
        })
    }
}

impl Listed<Collision, Vec<JobReference>> {
    fn candidates(&self, collision: &Collision) -> Result<&[JobReference], Failure> {
        self.more
            .get(collision.candidates.clone())
            .ok_or_else(|| Failure::internal("a collision has no candidates".to_owned()))
    }

    fn collision(&self, index: u32) -> Result<FactsCollision, Failure> {
        let collision = self.item(index)?;
        Ok(FactsCollision {
            key: FactsRow {
                row_set: 0,
                row: index,
            },
            candidate_count: count_of(self.candidates(collision)?)?,
            differs: collision.differs,
            has_manual_entry: collision.has_manual_entry,
        })
    }

    fn candidate(&self, collision: u32, index: u32) -> Result<FactsCandidate, Failure> {
        let collision = self.item(collision)?;
        let candidate = item_at(self.candidates(collision)?, index)?;
        let own_index = usize::try_from(index).unwrap_or(usize::MAX);
        Ok(FactsCandidate {
            rule: candidate.rule.into(),
            has_key: candidate.key.is_some(),
            key: optional_row(candidate.key, JOB_KEYS)?,
            fact: row_of(
                CANDIDATE_FACTS,
                collision.candidates.start.saturating_add(own_index),
            )?,
        })
    }
}

impl Listed<ReportedFile, FactsFileCheckProgress> {
    fn changed_file(&self, index: u32) -> Result<FactsChangedFile, Failure> {
        let ReportedFile {
            file,
            full_path,
            problem,
            job,
        } = self.item(index)?;
        let key = job.as_ref().and_then(|job| job.key);
        Ok(FactsChangedFile {
            file: FactsFileValue::new((file.origin(), file.path.as_path(), file.meta), full_path),
            problem: (*problem).into(),
            has_job: job.is_some(),
            rule: job
                .as_ref()
                .map_or(FactsRuleId { number: 0 }, |job| job.rule.into()),
            has_key: key.is_some(),
            key: optional_row(key, FILE_JOB_KEYS)?,
        })
    }
}

/// `row` is that of the entry in row set 0.
fn describe_entry(entry: &StoredManualEntry, row: u32) -> FactsManualEntry {
    FactsManualEntry {
        fact: FactsRow { row_set: 0, row },
        is_retraction: entry.is_retraction,
        note: bytes_to_facts_text(entry.note.as_bytes()),
        entered_at: entry.entered_at.into(),
    }
}

/// @brief Reads the next page of manual entries from `query`. Sets `*page` to NULL after the last
/// page.
/// @param query Query opened with `facts_query_manual_entries`.
/// @param max_rows Maximum number of rows to return in this page.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] page Receives the new page (caller frees with `facts_manual_entry_page_free`), or
/// NULL.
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
pub extern "C" fn facts_query_next_manual_entries(
    query: FactsQuery,
    max_rows: u32,
    cancel: FactsCancel,
    page: Option<&mut MaybeUninit<*mut FactsManualEntryPage>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let request = (query, max_rows, cancel);
    next_page(
        "facts_query_next_manual_entries",
        request,
        (page, "`page` is NULL"),
        error,
    )
}

/// @brief Counts the manual entries of a page.
/// @param page Page to read.
/// @param[out] count Receives their number.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_manual_entry_page_count(
    page: Option<&FactsManualEntryPage>,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    count_items(page.map(|page| &page.0), count)
}

/// @brief Returns the facts that it names. Read them as those of `facts_query_next`.
/// @param page Page to read.
/// @param[out] facts Receives the facts. They belong to `page` and are freed with it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_manual_entry_page_facts(
    page: Option<&FactsManualEntryPage>,
    facts: Option<&mut MaybeUninit<*const FactsData>>,
) -> FactsErrorCode {
    get_facts(page.map(|page| &page.0), facts)
}

/// @brief Frees a page of manual entries and its facts. Passing NULL does nothing.
/// @param page Page to free, or NULL.
///
/// # Safety
/// `page` must be NULL or a live pointer returned by `facts_query_next_manual_entries`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_manual_entry_page_free(page: *mut FactsManualEntryPage) {
    // SAFETY: forwarded from caller.
    unsafe { free(page) }
}

/// @brief Reads a manual entry. Its note stays valid until `page` is freed.
/// @param page Page to read.
/// @param index Which one, less than `facts_manual_entry_page_count`.
/// @param[out] entry Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_manual_entry(
    page: Option<&FactsManualEntryPage>,
    index: u32,
    entry: Option<&mut MaybeUninit<FactsManualEntry>>,
) -> FactsErrorCode {
    get(page.map(|page| &page.0), entry, "`entry` is NULL", |page| {
        page.manual_entry(index)
    })
}

/// @brief Reads the next page of outdated manual entries from `query`. Sets `*page` to NULL after the
/// last page.
/// @param query Query opened with `facts_query_outdated_manual_entries`.
/// @param max_rows Maximum number of rows to return in this page.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] page Receives the new page (caller frees with
/// `facts_outdated_manual_entry_page_free`), or NULL.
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
pub extern "C" fn facts_query_next_outdated_manual_entries(
    query: FactsQuery,
    max_rows: u32,
    cancel: FactsCancel,
    page: Option<&mut MaybeUninit<*mut FactsOutdatedManualEntryPage>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let request = (query, max_rows, cancel);
    next_page(
        "facts_query_next_outdated_manual_entries",
        request,
        (page, "`page` is NULL"),
        error,
    )
}

/// @brief Counts the outdated manual entries of a page.
/// @param page Page to read.
/// @param[out] count Receives their number.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_outdated_manual_entry_page_count(
    page: Option<&FactsOutdatedManualEntryPage>,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    count_items(page.map(|page| &page.0), count)
}

/// @brief Returns the facts that it names. Read them as those of `facts_query_next`.
/// @param page Page to read.
/// @param[out] facts Receives the facts. They belong to `page` and are freed with it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_outdated_manual_entry_page_facts(
    page: Option<&FactsOutdatedManualEntryPage>,
    facts: Option<&mut MaybeUninit<*const FactsData>>,
) -> FactsErrorCode {
    get_facts(page.map(|page| &page.0), facts)
}

/// @brief Frees a page of outdated manual entries and its facts. Passing NULL does nothing.
/// @param page Page to free, or NULL.
///
/// # Safety
/// `page` must be NULL or a live pointer returned by `facts_query_next_outdated_manual_entries`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_outdated_manual_entry_page_free(
    page: *mut FactsOutdatedManualEntryPage,
) {
    // SAFETY: forwarded from caller.
    unsafe { free(page) }
}

/// @brief Reads an outdated manual entry. Its note stays valid until `page` is freed.
/// @param page Page to read.
/// @param index Which one, less than `facts_outdated_manual_entry_page_count`.
/// @param[out] entry Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_outdated_manual_entry(
    page: Option<&FactsOutdatedManualEntryPage>,
    index: u32,
    entry: Option<&mut MaybeUninit<FactsOutdatedManualEntry>>,
) -> FactsErrorCode {
    get(page.map(|page| &page.0), entry, "`entry` is NULL", |page| {
        page.outdated_manual_entry(index)
    })
}

/// @brief Reads the next page of collisions from `query`. Sets `*page` to NULL after the last page.
/// @param query Query opened with `facts_query_collisions`.
/// @param max_rows Maximum number of rows to return in this page.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] page Receives the new page (caller frees with `facts_collision_page_free`), or NULL.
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
pub extern "C" fn facts_query_next_collisions(
    query: FactsQuery,
    max_rows: u32,
    cancel: FactsCancel,
    page: Option<&mut MaybeUninit<*mut FactsCollisionPage>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let request = (query, max_rows, cancel);
    next_page(
        "facts_query_next_collisions",
        request,
        (page, "`page` is NULL"),
        error,
    )
}

/// @brief Counts the collisions of a page.
/// @param page Page to read.
/// @param[out] count Receives their number.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_collision_page_count(
    page: Option<&FactsCollisionPage>,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    count_items(page.map(|page| &page.0), count)
}

/// @brief Returns the facts that it names. Read them as those of `facts_query_next`.
/// @param page Page to read.
/// @param[out] facts Receives the facts. They belong to `page` and are freed with it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_collision_page_facts(
    page: Option<&FactsCollisionPage>,
    facts: Option<&mut MaybeUninit<*const FactsData>>,
) -> FactsErrorCode {
    get_facts(page.map(|page| &page.0), facts)
}

/// @brief Frees a page of collisions and its facts. Passing NULL does nothing.
/// @param page Page to free, or NULL.
///
/// # Safety
/// `page` must be NULL or a live pointer returned by `facts_query_next_collisions`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_collision_page_free(page: *mut FactsCollisionPage) {
    // SAFETY: forwarded from caller.
    unsafe { free(page) }
}

/// @brief Reads a collision.
/// @param page Page to read.
/// @param index Which one, less than `facts_collision_page_count`.
/// @param[out] collision Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_collision(
    page: Option<&FactsCollisionPage>,
    index: u32,
    collision: Option<&mut MaybeUninit<FactsCollision>>,
) -> FactsErrorCode {
    get(
        page.map(|page| &page.0),
        collision,
        "`collision` is NULL",
        |page| page.collision(index),
    )
}

/// @brief Reads what one of the jobs of a collision outputs.
/// @param page Page to read.
/// @param collision Which one, less than `facts_collision_page_count`.
/// @param index Which candidate, less than `candidate_count`. The first is the holder, whose fact
/// counts unless there is a manual entry. The others follow in the order in which they would take
/// over.
/// @param[out] candidate Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `collision` or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_candidate(
    page: Option<&FactsCollisionPage>,
    collision: u32,
    index: u32,
    candidate: Option<&mut MaybeUninit<FactsCandidate>>,
) -> FactsErrorCode {
    get(
        page.map(|page| &page.0),
        candidate,
        "`candidate` is NULL",
        |page| page.candidate(collision, index),
    )
}

/// @brief Reads the next page of changed files from `query`. Sets `*page` to NULL after the last
/// page. A page can have no changed files: see `facts_changed_file_page_progress`.
/// @param query Query opened with `facts_query_changed_files`.
/// @param max_rows How many facts to check at once. A page can have more files.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] page Receives the new page (caller frees with `facts_changed_file_page_free`), or
/// NULL.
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
pub extern "C" fn facts_query_next_changed_files(
    query: FactsQuery,
    max_rows: u32,
    cancel: FactsCancel,
    page: Option<&mut MaybeUninit<*mut FactsChangedFilePage>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let request = (query, max_rows, cancel);
    next_page(
        "facts_query_next_changed_files",
        request,
        (page, "`page` is NULL"),
        error,
    )
}

/// @brief Counts the changed files of a page.
/// @param page Page to read.
/// @param[out] count Receives their number.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_changed_file_page_count(
    page: Option<&FactsChangedFilePage>,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    count_items(page.map(|page| &page.0), count)
}

/// @brief Tells how many files were checked up to and with a page.
/// @param page Page to read.
/// @param[out] progress Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_changed_file_page_progress(
    page: Option<&FactsChangedFilePage>,
    progress: Option<&mut MaybeUninit<FactsFileCheckProgress>>,
) -> FactsErrorCode {
    get(
        page.map(|page| &page.0),
        progress,
        "`progress` is NULL",
        |page| Ok(page.more),
    )
}

/// @brief Returns the keys of the jobs that wrote the files. Read them as those of
/// `facts_query_next`.
/// @param page Page to read.
/// @param[out] facts Receives the facts. They belong to `page` and are freed with it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_changed_file_page_facts(
    page: Option<&FactsChangedFilePage>,
    facts: Option<&mut MaybeUninit<*const FactsData>>,
) -> FactsErrorCode {
    get_facts(page.map(|page| &page.0), facts)
}

/// @brief Frees a page of changed files and its facts. Passing NULL does nothing.
/// @param page Page to free, or NULL.
///
/// # Safety
/// `page` must be NULL or a live pointer returned by `facts_query_next_changed_files`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_changed_file_page_free(page: *mut FactsChangedFilePage) {
    // SAFETY: forwarded from caller.
    unsafe { free(page) }
}

/// @brief Reads a changed file. Its texts stay valid until `page` is freed.
/// @param page Page to read.
/// @param index Which one, less than `facts_changed_file_page_count`.
/// @param[out] file Receives it.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `page` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_changed_file(
    page: Option<&FactsChangedFilePage>,
    index: u32,
    file: Option<&mut MaybeUninit<FactsChangedFile>>,
) -> FactsErrorCode {
    get(page.map(|page| &page.0), file, "`file` is NULL", |page| {
        page.changed_file(index)
    })
}

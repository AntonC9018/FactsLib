//! Reading manual entries and collisions.

use std::mem::MaybeUninit;
use std::sync::atomic::AtomicBool;

use facts_core::{
    Candidate, Collision, CollisionPage, Engine, EngineError, FactBatch, FactId, KindId,
    OutdatedManualEntry, StoredManualEntry,
};
use facts_sqlite::SqliteDatabase;

use crate::data::{FactsData, FactsRow, count_of, get_position};
use crate::error::{FactsErrorCode, FactsText, Failure};
use crate::handles::{Queried, QueryHandle};
use crate::types::{FactsRuleId, FactsTimestamp, bytes_to_facts_text};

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

const NO_ROW: FactsRow = FactsRow { row_set: 0, row: 0 };

/// The row set of what the jobs of outdated entries output.
const JOBS_FACTS: u32 = 1;
/// The row set of the facts of candidates.
const CANDIDATE_FACTS: u32 = 1;
/// The first row set with the keys of candidates' jobs.
const JOB_KEYS: u32 = 2;

/// What the rows of a page are.
pub(crate) enum Report {
    ManualEntries(Vec<StoredManualEntry>),
    OutdatedManualEntries(Vec<OutdatedManualEntry>),
    Collisions {
        collisions: Vec<Collision>,
        candidates: Vec<Candidate>,
    },
}

/// One page of what a query reads.
pub(crate) struct Page {
    pub(crate) row_sets: Vec<(KindId, FactBatch)>,
    /// `None` if the rows are current facts.
    pub(crate) report: Option<Report>,
    pub(crate) next_after: Option<FactId>,
}

impl Page {
    pub(crate) fn is_empty(&self) -> bool {
        self.row_sets
            .first()
            .is_none_or(|(_, facts)| facts.is_empty())
    }
}

/// Reads the page of `query` that follows `after`.
pub(crate) fn read_page(
    engine: &mut Engine<SqliteDatabase>,
    query: &QueryHandle,
    after: Option<FactId>,
    max_rows: u32,
    stopped: &AtomicBool,
) -> Result<Page, EngineError> {
    let partition = query.partition.partition_id;
    let kind = query.kind;
    let filter = query.filter.as_ref();
    Ok(match query.reads {
        Queried::Current => {
            let page = engine.current_page(partition, kind, filter, after, max_rows, stopped)?;
            Page {
                row_sets: vec![(kind, page.facts)],
                report: None,
                next_after: page.next_after,
            }
        }
        Queried::ManualEntries => {
            let page = engine.manual_entries(partition, kind, filter, after, max_rows, stopped)?;
            Page {
                row_sets: vec![(kind, page.facts)],
                report: Some(Report::ManualEntries(page.entries)),
                next_after: page.next_after,
            }
        }
        Queried::OutdatedManualEntries => {
            let page = engine
                .outdated_manual_entries(partition, kind, filter, after, max_rows, stopped)?;
            Page {
                row_sets: vec![(kind, page.facts), (kind, page.jobs_facts)],
                report: Some(Report::OutdatedManualEntries(page.entries)),
                next_after: page.next_after,
            }
        }
        Queried::Collisions => {
            let page = engine.collisions(partition, kind, filter, after, max_rows, stopped)?;
            collision_page(kind, page)
        }
    })
}

fn collision_page(kind: KindId, page: CollisionPage) -> Page {
    let mut row_sets = vec![(kind, page.keys), (kind, page.facts)];
    row_sets.extend(page.job_keys);
    Page {
        row_sets,
        report: Some(Report::Collisions {
            collisions: page.collisions,
            candidates: page.candidates,
        }),
        next_after: page.next_after,
    }
}

impl FactsData {
    fn manual_entry(&self, index: u32) -> Result<FactsManualEntry, Failure> {
        let Some(Report::ManualEntries(entries)) = &self.report else {
            return Err(Failure::invalid_argument("`data` is not of manual entries"));
        };
        Ok(describe_entry(item_at(entries, index)?, index))
    }

    fn outdated_manual_entry(&self, index: u32) -> Result<FactsOutdatedManualEntry, Failure> {
        let Some(Report::OutdatedManualEntries(entries)) = &self.report else {
            return Err(Failure::invalid_argument(
                "`data` is not of outdated manual entries",
            ));
        };
        let OutdatedManualEntry { entry, then, now } = item_at(entries, index)?;
        let jobs_row = |row: &Option<usize>| row.map_or(Ok(NO_ROW), |row| row_of(JOBS_FACTS, row));
        Ok(FactsOutdatedManualEntry {
            entry: describe_entry(entry, index),
            has_then: then.is_some(),
            then: jobs_row(then)?,
            has_now: now.is_some(),
            now: jobs_row(now)?,
        })
    }

    fn collision_list(&self) -> Result<(&[Collision], &[Candidate]), Failure> {
        match &self.report {
            Some(Report::Collisions {
                collisions,
                candidates,
            }) => Ok((collisions, candidates)),
            Some(Report::ManualEntries(_) | Report::OutdatedManualEntries(_)) | None => {
                Err(Failure::invalid_argument("`data` is not of collisions"))
            }
        }
    }

    fn collision(&self, index: u32) -> Result<FactsCollision, Failure> {
        let (collisions, candidates) = self.collision_list()?;
        let collision = item_at(collisions, index)?;
        Ok(FactsCollision {
            key: FactsRow {
                row_set: 0,
                row: index,
            },
            candidate_count: count_of(own_candidates(collision, candidates)?)?,
            differs: collision.differs,
            has_manual_entry: collision.has_manual_entry,
        })
    }

    fn candidate(&self, collision: u32, index: u32) -> Result<FactsCandidate, Failure> {
        let (collisions, candidates) = self.collision_list()?;
        let collision = item_at(collisions, collision)?;
        let candidate = item_at(own_candidates(collision, candidates)?, index)?;
        let own_index = usize::try_from(index).unwrap_or(usize::MAX);
        let key = candidate.job_key.map(|key| {
            let row_set = u32::try_from(key.batch).unwrap_or(u32::MAX);
            row_of(JOB_KEYS.saturating_add(row_set), key.row)
        });
        Ok(FactsCandidate {
            rule: candidate.rule.into(),
            has_key: key.is_some(),
            key: key.transpose()?.unwrap_or(NO_ROW),
            fact: row_of(
                CANDIDATE_FACTS,
                collision.candidates.start.saturating_add(own_index),
            )?,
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

fn own_candidates<'a>(
    collision: &Collision,
    candidates: &'a [Candidate],
) -> Result<&'a [Candidate], Failure> {
    candidates
        .get(collision.candidates.clone())
        .ok_or_else(|| Failure::internal("a collision has no candidates".to_owned()))
}

fn row_of(row_set: u32, row: usize) -> Result<FactsRow, Failure> {
    let row = u32::try_from(row)
        .map_err(|err| Failure::internal(format!("a row number exceeds u32: {err}")))?;
    Ok(FactsRow { row_set, row })
}

fn item_at<T>(items: &[T], index: u32) -> Result<&T, Failure> {
    usize::try_from(index)
        .ok()
        .and_then(|index| items.get(index))
        .ok_or_else(|| Failure::invalid_argument("An index is out of range"))
}

/// @brief Reads a manual entry. Its note stays valid until `data` is freed.
/// @param data Data of a query opened with `facts_query_manual_entries`.
/// @param index Which entry, less than the `facts_row_count` of row set 0.
/// @param[out] entry Receives the entry.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, `data` is of another query, or `index` is
/// out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `data` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_manual_entry(
    data: Option<&FactsData>,
    index: u32,
    entry: Option<&mut MaybeUninit<FactsManualEntry>>,
) -> FactsErrorCode {
    get_position(data, entry, "`entry` is NULL", |data| {
        data.manual_entry(index)
    })
}

/// @brief Reads an outdated manual entry. Its note stays valid until `data` is freed.
/// @param data Data of a query opened with `facts_query_outdated_manual_entries`.
/// @param index Which entry, less than the `facts_row_count` of row set 0.
/// @param[out] entry Receives the entry.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, `data` is of another query, or `index` is
/// out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `data` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_outdated_manual_entry(
    data: Option<&FactsData>,
    index: u32,
    entry: Option<&mut MaybeUninit<FactsOutdatedManualEntry>>,
) -> FactsErrorCode {
    get_position(data, entry, "`entry` is NULL", |data| {
        data.outdated_manual_entry(index)
    })
}

/// @brief Reads a collision.
/// @param data Data of a query opened with `facts_query_collisions`.
/// @param index Which collision, less than the `facts_row_count` of row set 0.
/// @param[out] collision Receives the collision.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, `data` is of another query, or `index` is
/// out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `data` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_collision(
    data: Option<&FactsData>,
    index: u32,
    collision: Option<&mut MaybeUninit<FactsCollision>>,
) -> FactsErrorCode {
    get_position(data, collision, "`collision` is NULL", |data| {
        data.collision(index)
    })
}

/// @brief Reads what one of the jobs of a collision outputs.
/// @param data Data of a query opened with `facts_query_collisions`.
/// @param collision Which collision, less than the `facts_row_count` of row set 0.
/// @param index Which candidate, less than `candidate_count`. The first is the holder, whose fact
/// counts unless there is a manual entry. The others follow in the order in which they would take over.
/// @param[out] candidate Receives the candidate.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, `data` is of another query, or `collision`
/// or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `data` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_candidate(
    data: Option<&FactsData>,
    collision: u32,
    index: u32,
    candidate: Option<&mut MaybeUninit<FactsCandidate>>,
) -> FactsErrorCode {
    get_position(data, candidate, "`candidate` is NULL", |data| {
        data.candidate(collision, index)
    })
}

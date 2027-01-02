//! Reading the pages of queries.

use std::mem::MaybeUninit;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use facts_core::{FactBatch, FactId, Filter, KindId, RowPosition};

use crate::data::{FactsData, FactsRow, count_of, read_data};
use crate::error::{FactsError, FactsErrorCode, Failure};
use crate::guard;
use crate::handles::{FactsCancel, FactsQuery, PartitionHandle, get_query, lock};
use crate::history::{AttemptsQuery, RunsQuery};
use crate::job_queries::JobsQuery;
use crate::reports::ChangedFilesQuery;

/// Reads facts of one kind, or what is known about them.
#[derive(Debug)]
pub(crate) struct KindQuery {
    pub(crate) kind: KindId,
    pub(crate) filter: Option<Filter>,
    /// The last fact of the page before.
    pub(crate) after: Option<FactId>,
}

/// What a query reads, and how far it is.
#[derive(Debug)]
pub(crate) enum Queried {
    Facts(FactsSource),
    ManualEntries(KindQuery),
    OutdatedManualEntries(KindQuery),
    Collisions(KindQuery),
    ChangedFiles(ChangedFilesQuery),
    Jobs(JobsQuery),
    Attempts(AttemptsQuery),
    Runs(RunsQuery),
}

#[derive(Debug)]
pub(crate) enum FactsSource {
    Current(KindQuery),
    /// The facts that have the file at this path.
    ByFile(PathBuf),
}

#[derive(Debug)]
pub(crate) struct QueryState {
    pub(crate) queried: Queried,
    pub(crate) is_done: bool,
}

/// A page that `facts_query_next` or one of the functions like it returns.
pub(crate) trait QueryPage: Sized {
    /// What is read, and how far it is.
    type Query;
    const WRONG_QUERY: &'static str;

    /// Returns `None` if the query is for another type of page.
    fn query_of(queried: &mut Queried) -> Option<&mut Self::Query>;

    /// Reads the next page and moves `query` behind it. A call that fails leaves `query` where it was.
    fn read(
        query: &mut Self::Query,
        partition: &PartitionHandle,
        max_rows: u32,
        stopped: &Arc<AtomicBool>,
    ) -> Result<Read<Self>, Failure>;

    fn is_empty(&self) -> bool;
}

pub(crate) struct Read<P> {
    pub(crate) page: P,
    pub(crate) is_last: bool,
}

/// The items of a page or of another result, and the facts that they name.
pub(crate) struct Listed<Item, More = ()> {
    pub(crate) facts: FactsData,
    pub(crate) items: Vec<Item>,
    pub(crate) more: More,
}

impl<Item, More> Listed<Item, More> {
    pub(crate) fn new(
        partition: &PartitionHandle,
        row_sets: Vec<(KindId, impl Into<Arc<FactBatch>>)>,
        items: Vec<Item>,
        more: More,
    ) -> Result<Self, Failure> {
        Ok(Self {
            facts: FactsData::new(row_sets, partition)?,
            items,
            more,
        })
    }

    pub(crate) fn item(&self, index: u32) -> Result<&Item, Failure> {
        item_at(&self.items, index)
    }
}

/// Does the work of `facts_query_next` and of the functions like it. `name` is that of the function.
pub(crate) fn next_page<P: QueryPage>(
    name: &'static str,
    (query, max_rows, cancel): (FactsQuery, u32, FactsCancel),
    (page, null_message): (Option<&mut MaybeUninit<*mut P>>, &'static str),
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let page_out = page.ok_or_else(|| Failure::invalid_argument(null_message))?;
        if max_rows == 0 {
            return Err(Failure::invalid_value(
                "max_rows must be greater than zero".to_owned(),
            ));
        }
        let handle = get_query(query)?;
        handle.run(name, cancel, |stopped| {
            let mut state = lock(&handle.state)?;
            if stopped.load(Ordering::Acquire) {
                return Err(Failure::cancelled());
            }
            let is_done = state.is_done;
            let query = P::query_of(&mut state.queried)
                .ok_or_else(|| Failure::invalid_argument(P::WRONG_QUERY))?;
            let read = if is_done {
                None
            } else {
                Some(P::read(query, &handle.partition, max_rows, stopped)?)
            };
            let page = match read {
                Some(read) => {
                    state.is_done = read.is_last;
                    (!read.is_last || !read.page.is_empty()).then_some(read.page)
                }
                None => None,
            };
            page_out.write(page.map_or(std::ptr::null_mut(), |page| Box::into_raw(Box::new(page))));
            Ok(())
        })
    })
}

/// Does the work of a getter of a page.
pub(crate) fn get<T, Item, More>(
    page: Option<&Listed<Item, More>>,
    value: Option<&mut MaybeUninit<T>>,
    null_message: &'static str,
    read: impl FnOnce(&Listed<Item, More>) -> Result<T, Failure>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let page = page.ok_or_else(|| Failure::invalid_argument("`page` is NULL"))?;
        read_data(&page.facts, value, null_message, |_| read(page))
    })
}

pub(crate) fn count_items<Item, More>(
    page: Option<&Listed<Item, More>>,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    get(page, count, "`count` is NULL", |page| count_of(&page.items))
}

pub(crate) fn get_facts<Item, More>(
    page: Option<&Listed<Item, More>>,
    facts: Option<&mut MaybeUninit<*const FactsData>>,
) -> FactsErrorCode {
    get(page, facts, "`facts` is NULL", |page| {
        Ok(std::ptr::from_ref(&page.facts))
    })
}

/// # Safety
/// `owned` must be NULL, or come from `Box::into_raw` and not be used again.
pub(crate) unsafe fn free<T>(owned: *mut T) {
    if !owned.is_null() {
        // SAFETY: forwarded from caller.
        let _ = unsafe { Box::from_raw(owned) };
    }
}

pub(crate) const NO_ROW: FactsRow = FactsRow { row_set: 0, row: 0 };

/// Finds a fact of a list of batches, of which `first` is the row set of the first one.
pub(crate) fn row_at(position: RowPosition, first: u32) -> Result<FactsRow, Failure> {
    let row_set = u32::try_from(position.batch)
        .ok()
        .and_then(|batch| first.checked_add(batch))
        .ok_or_else(|| Failure::internal("a row set number exceeds u32".to_owned()))?;
    row_of(row_set, position.row)
}

/// Like [`row_at`], but without a position it returns [`NO_ROW`].
pub(crate) fn optional_row(position: Option<RowPosition>, first: u32) -> Result<FactsRow, Failure> {
    position.map_or(Ok(NO_ROW), |position| row_at(position, first))
}

pub(crate) fn row_of(row_set: u32, row: usize) -> Result<FactsRow, Failure> {
    let row = u32::try_from(row)
        .map_err(|err| Failure::internal(format!("a row number exceeds u32: {err}")))?;
    Ok(FactsRow { row_set, row })
}

pub(crate) fn item_at<T>(items: &[T], index: u32) -> Result<&T, Failure> {
    usize::try_from(index)
        .ok()
        .and_then(|index| items.get(index))
        .ok_or_else(|| Failure::invalid_argument("An index is out of range"))
}

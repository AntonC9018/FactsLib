//! Filter builders and paginated current-facts queries.

use std::mem::MaybeUninit;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use facts_core::{Filter, Fingerprint, KindId, Property, PropertyRole, Schema, Value};

use crate::compared::{
    compared_fingerprint, compared_hash, compared_integer, compared_text, compared_timestamp,
};
use crate::data::FactsData;
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{
    CLOSED_QUERY, FactQuery, FactsCancel, FactsEngine, FactsPartition, FactsQuery, Gate, NO_CANCEL,
    PartitionChild, QUERIES, Queried, QueryHandle, QueryState, get_engine, get_partition,
    get_query, lock, lock_recover,
};
use crate::reports::{Next, Page, check_files, read_page};
use crate::types::{
    FactsFileHashing, FactsHash, FactsKindId, FactsPropertyId, FactsTimestamp, read_option,
    text_as_str,
};

/// SQLite refuses expressions nested more than 1000 deep, and each condition can add a level. The
/// limit also keeps code that recurses through a filter from overflowing the stack.
const MAX_CONDITIONS: usize = 900;

/// How `facts_query_changed_files` compares files. All zero is the default.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsChangedFilesOptions {
    pub hashing: MaybeUninit<FactsFileHashing>,
}

/// Postfix filter expression owned by the caller and freed with `facts_filter_free`.
pub struct FactsFilter {
    schema: Arc<Schema>,
    kind: KindId,
    stack: Vec<Filter>,
    /// Counts the combined conditions too, and each negation as one.
    condition_count: usize,
}

impl std::fmt::Debug for FactsFilter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FactsFilter")
            .field("kind", &self.kind)
            .field("depth", &self.stack.len())
            .finish_non_exhaustive()
    }
}

impl FactsFilter {
    fn property(&self, property: FactsPropertyId) -> Result<&Property, Failure> {
        self.schema
            .kind(self.kind)
            .and_then(|kind| kind.property(property.into()))
            .ok_or_else(|| Failure::invalid_property("Property index is out of range", property))
    }

    /// Returns the whole filter, for a query of facts of `kind`.
    fn expression(&self, kind: KindId, schema: &Arc<Schema>) -> Result<Filter, Failure> {
        if self.kind != kind {
            return Err(Failure::invalid_argument(
                "Filter was created for a different kind",
            ));
        }
        if !Arc::ptr_eq(&self.schema, schema) && self.schema != *schema {
            return Err(Failure::invalid_argument(
                "Filter schema does not match engine schema",
            ));
        }
        match self.stack.as_slice() {
            [filter] => Ok(filter.clone()),
            _ => Err(Failure::invalid_argument(
                "Filter must contain exactly one combined expression",
            )),
        }
    }

    /// Makes sure that the filter can become one level deeper.
    fn count_condition(&mut self) -> Result<(), Failure> {
        if self.condition_count == MAX_CONDITIONS {
            return Err(Failure::invalid_argument(
                "A filter can have at most 900 conditions and negations",
            ));
        }
        self.condition_count = self.condition_count.saturating_add(1);
        Ok(())
    }

    fn push_equals(&mut self, property: FactsPropertyId, value: Value<'_>) -> Result<(), Failure> {
        self.count_condition()?;
        // The fingerprint is `None` only for a missing value, which is how a filter finds those.
        self.stack
            .push(Filter::Equals(property.into(), Fingerprint::of(value)));
        Ok(())
    }
}

/// @brief Creates an empty postfix filter for `kind` on `engine`. It can have 900
/// conditions, and each negation counts as one.
/// @param engine Open engine handle.
/// @param kind Fact kind id to filter.
/// @param[out] filter Receives the new filter pointer. Caller frees it with `facts_filter_free`.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL or `kind` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_create(
    engine: FactsEngine,
    kind: FactsKindId,
    filter: Option<&mut MaybeUninit<*mut FactsFilter>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let filter_out = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let engine = get_engine(engine)?;
        engine.run("facts_filter_create", |stopped| {
            let schema = {
                let state = engine.lock_state(stopped)?;
                let core_engine = state.engine()?;
                if core_engine.schema().kind(kind.into()).is_none() {
                    return Err(Failure::invalid_argument("`kind` is out of range"));
                }
                Arc::clone(core_engine.schema())
            };
            let created = Box::new(FactsFilter {
                schema,
                kind: kind.into(),
                stack: Vec::new(),
                condition_count: 0,
            });
            filter_out.write(Box::into_raw(created));
            Ok(())
        })
    })
}

/// @brief Pushes an equality condition for an integer or boolean property onto `filter`.
/// @param filter Filter to update.
/// @param property Property id.
/// @param value Integer value, or 0 or 1 for a boolean property.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, type, or boolean value.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_integer(
    filter: Option<&mut FactsFilter>,
    property: FactsPropertyId,
    value: i64,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let value = compared_integer((property, filter.property(property)?), value)?;
        filter.push_equals(property, value)
    })
}

/// @brief Pushes an equality condition for a timestamp property onto `filter`.
/// @param filter Filter to update.
/// @param property Property id.
/// @param value Timestamp value.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, or type, or too many conditions.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_timestamp(
    filter: Option<&mut FactsFilter>,
    property: FactsPropertyId,
    value: FactsTimestamp,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let value = compared_timestamp((property, filter.property(property)?), value)?;
        filter.push_equals(property, value)
    })
}

/// @brief Pushes an equality condition for a text or bytes property onto `filter`.
/// @param filter Filter to update.
/// @param property Property id.
/// @param value UTF-8 text for a text property, or arbitrary bytes for a bytes property.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, type, or UTF-8, or too many
/// conditions.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_text(
    filter: Option<&mut FactsFilter>,
    property: FactsPropertyId,
    value: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let value = unsafe { compared_text((property, filter.property(property)?), value) }?;
        filter.push_equals(property, value)
    })
}

/// @brief Pushes an equality condition for a hash or file property onto `filter`.
/// @param filter Filter to update.
/// @param property Property id.
/// @param value Hash to compare against.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, or type, or too many conditions.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_hash(
    filter: Option<&mut FactsFilter>,
    property: FactsPropertyId,
    value: Option<&FactsHash>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let value = compared_hash((property, filter.property(property)?), value)?;
        filter.push_equals(property, value)
    })
}

/// @brief Pushes an equality condition for a fingerprint or value text/bytes property onto `filter`.
/// @param filter Filter to update.
/// @param property Property id.
/// @param value Fingerprint bytes (at most 32 bytes).
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, type, or length over 32, or too
/// many conditions.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_fingerprint(
    filter: Option<&mut FactsFilter>,
    property: FactsPropertyId,
    value: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let value = unsafe { compared_fingerprint((property, filter.property(property)?), value) }?;
        filter.push_equals(property, value)
    })
}

/// @brief Pushes a condition matching rows where an optional `property` is missing.
/// @param filter Filter to update.
/// @param property Property id of an optional property.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, or non-optional property, or too
/// many conditions.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_missing(
    filter: Option<&mut FactsFilter>,
    property: FactsPropertyId,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let prop = filter.property(property)?;
        if prop.role != PropertyRole::Optional {
            return Err(Failure::invalid_property(
                "Cannot filter for missing on a non-optional property",
                property,
            ));
        }
        filter.push_equals(property, Value::Missing)
    })
}

/// @brief Replaces the top two filter conditions with their logical conjunction.
/// @param filter Filter to update.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL or `filter` has fewer than two conditions.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_and(
    filter: Option<&mut FactsFilter>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || combine_top_two(filter, Filter::And))
}

/// @brief Replaces the top two filter conditions with their logical disjunction.
/// @param filter Filter to update.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL or `filter` has fewer than two conditions.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_or(
    filter: Option<&mut FactsFilter>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || combine_top_two(filter, Filter::Or))
}

/// @brief Negates the top filter condition.
/// @param filter Filter to update.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `filter` has no condition, or too many.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_not(
    filter: Option<&mut FactsFilter>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        if filter.stack.is_empty() {
            return Err(Failure::invalid_argument(
                "Filter has no condition to negate",
            ));
        }
        filter.count_condition()?;
        let negated = filter
            .stack
            .pop()
            .ok_or_else(|| Failure::internal("missing filter operand".to_owned()))?;
        filter.stack.push(Filter::Not(Box::new(negated)));
        Ok(())
    })
}

fn combine_top_two(
    filter: Option<&mut FactsFilter>,
    combine: fn(Box<Filter>, Box<Filter>) -> Filter,
) -> Result<(), Failure> {
    let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
    if filter.stack.len() < 2 {
        return Err(Failure::invalid_argument(
            "Filter needs at least two conditions to combine",
        ));
    }
    let (Some(right), Some(left)) = (filter.stack.pop(), filter.stack.pop()) else {
        return Err(Failure::internal("missing filter operand".to_owned()));
    };
    filter.stack.push(combine(Box::new(left), Box::new(right)));
    Ok(())
}

/// @brief Frees a filter created by `facts_filter_create`. Passing NULL does nothing.
/// @param filter Filter to free, or NULL.
///
/// # Safety
/// `filter` must be NULL or a live pointer returned by `facts_filter_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_filter_free(filter: *mut FactsFilter) {
    if !filter.is_null() {
        // SAFETY: caller guarantees `filter` was allocated by `facts_filter_create` and is not freed twice.
        let _ = unsafe { Box::from_raw(filter) };
    }
}

/// @brief Opens a cursor over current facts of `kind` in `partition`.
/// @param partition Open partition handle.
/// @param kind Fact kind id to query.
/// @param filter Optional filter built for `kind` on the same engine, or NULL.
/// @param[out] query Receives the opened query handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, kind, or malformed filter.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_current(
    partition: FactsPartition,
    kind: FactsKindId,
    filter: Option<&FactsFilter>,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let reads = FactQuery::Current;
    open_fact_query(
        "facts_query_current",
        reads,
        partition,
        kind,
        filter,
        query,
        error,
    )
}

/// @brief Opens a cursor over the manual entries of `kind` in `partition`, in the order of their
/// facts.
///
/// Read an entry with `facts_get_manual_entry`. There is one for each row of row set 0. A filter that
/// uses a property outside the key leaves out retractions.
/// @param partition Open partition handle.
/// @param kind Fact kind id to query. There are no entries if the host records its facts.
/// @param filter Optional filter built for `kind` on the same engine, or NULL.
/// @param[out] query Receives the opened query handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, kind, or malformed filter.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_manual_entries(
    partition: FactsPartition,
    kind: FactsKindId,
    filter: Option<&FactsFilter>,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let reads = FactQuery::ManualEntries;
    open_fact_query(
        "facts_query_manual_entries",
        reads,
        partition,
        kind,
        filter,
        query,
        error,
    )
}

/// @brief Like `facts_query_manual_entries`, but only for entries whose jobs now output something else
/// than when they were entered, unless the jobs now agree with the entry.
///
/// Read an entry with `facts_get_outdated_manual_entry`.
/// @param partition Open partition handle.
/// @param kind Fact kind id to query. There are no entries if the host records its facts.
/// @param filter Optional filter built for `kind` on the same engine, or NULL.
/// @param[out] query Receives the opened query handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, kind, or malformed filter.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_outdated_manual_entries(
    partition: FactsPartition,
    kind: FactsKindId,
    filter: Option<&FactsFilter>,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let reads = FactQuery::OutdatedManualEntries;
    let name = "facts_query_outdated_manual_entries";
    open_fact_query(name, reads, partition, kind, filter, query, error)
}

/// @brief Opens a cursor over the facts of `kind` in `partition` that several jobs output.
///
/// Read them with `facts_get_collision` and `facts_get_candidate`. There is a collision for each row of
/// row set 0.
/// @param partition Open partition handle.
/// @param kind Fact kind id to query. There are no collisions if the host records its facts.
/// @param filter Optional filter built for `kind` on the same engine, or NULL. It can only use
/// properties of the key. Otherwise `facts_query_next` returns `FACTS_ERROR_INVALID_VALUE`.
/// @param[out] query Receives the opened query handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, kind, or malformed filter.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_collisions(
    partition: FactsPartition,
    kind: FactsKindId,
    filter: Option<&FactsFilter>,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let reads = FactQuery::Collisions;
    open_fact_query(
        "facts_query_collisions",
        reads,
        partition,
        kind,
        filter,
        query,
        error,
    )
}

/// @brief Opens a query for the files of current facts that are missing or not as they were recorded.
/// Read it with `facts_query_next`, whose `max_rows` then limits how many facts are checked at once, and
/// `facts_get_changed_file`.
///
/// It checks the files of input folders, jobs and manual entries, and reports one that several facts have
/// once. A file with the recorded size and time counts as unchanged. If only the time of a file
/// changed, its new time is saved.
/// @param partition Open partition handle.
/// @param options How to compare the files, or NULL for the defaults.
/// @param[out] query Receives the opened query handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or an option is unknown.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_changed_files(
    partition: FactsPartition,
    options: Option<&FactsChangedFilesOptions>,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let query = query.ok_or_else(|| Failure::invalid_argument("`query` is NULL"))?;
        // SAFETY: C callers pass initialized options.
        let hashing = unsafe { read_option(options.map(|options| &options.hashing)) }?;
        let reads = Queried::ChangedFiles { hashing };
        open_query("facts_query_changed_files", partition, query, |_| Ok(reads))
    })
}

/// @brief Opens a query for the current facts that have the file at a path on disk. `facts_query_next`
/// returns all of them in one page, with a row set for each kind that has any. See
/// `facts_row_set_count` and `facts_row_set_kind`.
///
/// The file can be in an input folder of the partition, or one that a job or change set wrote. It can also
/// be in an output folder: then it counts by its name, so it can be edited, and several facts have it if
/// their names collide. It does not have to exist. There are no facts if the engine does not know the
/// path.
/// @param partition Open partition handle.
/// @param full_path Path on disk as UTF-8.
/// @param[out] query Receives the opened query handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, UTF-8, or an empty path.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_facts_by_file(
    partition: FactsPartition,
    full_path: FactsText,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let query = query.ok_or_else(|| Failure::invalid_argument("`query` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let full_path = unsafe {
            text_as_str(
                full_path,
                "`full_path.data` is NULL",
                "`full_path` is not valid UTF-8",
            )
        }?;
        if full_path.is_empty() || full_path.contains('\0') {
            return Err(Failure::invalid_argument(
                "`full_path` must not be empty or contain NUL bytes",
            ));
        }
        let reads = Queried::FactsByFile(PathBuf::from(full_path));
        open_query("facts_query_facts_by_file", partition, query, |_| Ok(reads))
    })
}

/// Does the work of the C function `name`, which opens a query for facts of one kind.
fn open_fact_query(
    name: &'static str,
    query_kind: FactQuery,
    partition: FactsPartition,
    kind: FactsKindId,
    filter: Option<&FactsFilter>,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let query = query.ok_or_else(|| Failure::invalid_argument("`query` is NULL"))?;
        open_query(name, partition, query, |schema| {
            let kind = KindId::from(kind);
            if schema.kind(kind).is_none() {
                return Err(Failure::invalid_argument("`kind` is out of range"));
            }
            let filter = filter
                .map(|filter| filter.expression(kind, schema))
                .transpose()?;
            Ok(Queried::Facts {
                kind,
                filter,
                query: query_kind,
            })
        })
    })
}

/// Does the work of the C function `name`, which opens a query. `reads` tells what it reads.
fn open_query(
    name: &'static str,
    partition: FactsPartition,
    query: &mut MaybeUninit<FactsQuery>,
    reads: impl FnOnce(&Arc<Schema>) -> Result<Queried, Failure>,
) -> Result<(), Failure> {
    let partition_handle_id = partition.id;
    let partition = get_partition(partition)?;
    partition.run(name, NO_CANCEL, |stopped| {
        // Stays locked until the query is in both lists.
        let mut state = partition.engine.lock_state(stopped)?;
        let reads = reads(state.engine()?.schema())?;
        let id = lock(&QUERIES)?.insert(Arc::new(QueryHandle {
            partition: Arc::clone(&partition),
            reads,
            gate: Gate::new(),
            state: Mutex::default(),
        }))?;
        state.queries.push(PartitionChild {
            id,
            partition: partition_handle_id,
        });
        query.write(FactsQuery { id });
        Ok(())
    })
}

/// @brief Reads the next page of facts from `query`. Sets `*data` to NULL after the last page.
/// @param query Open query handle.
/// @param max_rows Maximum number of rows to return in this page.
/// @param cancel Cancellation handle, or id 0 if not cancellable.
/// @param[out] data Receives the new data pointer (caller frees with `facts_data_free`), or NULL.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_VALUE `max_rows` is 0.
/// @retval FACTS_ERROR_INVALID_HANDLE `query`, `cancel`, or a parent handle is invalid or closed.
/// @retval FACTS_ERROR_CANCELLED The query was cancelled.
/// @retval FACTS_ERROR_DATABASE A SQLite error occurred. Sets `data.database`.
/// @retval FACTS_ERROR_DATABASE_BUSY The database is busy.
/// @retval FACTS_ERROR_DAMAGED_DATA Stored database metadata or rows are damaged.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_next(
    query: FactsQuery,
    max_rows: u32,
    cancel: FactsCancel,
    data: Option<&mut MaybeUninit<*mut FactsData>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let data_out = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        if max_rows == 0 {
            return Err(Failure::invalid_value(
                "max_rows must be greater than zero".to_owned(),
            ));
        }
        let handle = get_query(query)?;
        handle.run("facts_query_next", cancel, |stopped| {
            let mut query_state = lock(&handle.state)?;
            if stopped.load(Ordering::Acquire) {
                return Err(Failure::cancelled());
            }
            if query_state.done {
                data_out.write(std::ptr::null_mut());
                return Ok(());
            }

            let page = next_page(&handle, &mut query_state, max_rows, stopped)?;
            let next = page.next;
            if page.is_empty() && next == Next::End {
                query_state.done = true;
                data_out.write(std::ptr::null_mut());
                return Ok(());
            }

            let wrapped = Box::new(FactsData::from_page(
                page,
                handle.partition.folders.clone(),
                Arc::clone(&handle.partition.engine),
            )?);
            match next {
                Next::After(fact) => query_state.next_after = Some(fact),
                Next::Check => {}
                Next::End => query_state.done = true,
            }
            data_out.write(Box::into_raw(wrapped));
            Ok(())
        })
    })
}

/// Reads the page that `state` is at.
fn next_page(
    query: &QueryHandle,
    state: &mut QueryState,
    max_rows: u32,
    stopped: &Arc<AtomicBool>,
) -> Result<Page, Failure> {
    let partition = &query.partition;
    match &query.reads {
        Queried::Facts {
            kind,
            filter,
            query,
        } => Ok(read_page(
            partition.engine.lock_state(stopped)?.engine_mut()?,
            partition.partition_id,
            (*kind, filter.as_ref(), *query),
            state.next_after,
            max_rows,
            stopped,
        )?),
        Queried::ChangedFiles { hashing } => {
            check_files(partition, &mut state.check, *hashing, max_rows, stopped)
        }
        Queried::FactsByFile(path) => {
            let mut engine = partition.engine.lock_state(stopped)?;
            let facts = engine.engine_mut()?.facts_by_file(
                partition.partition_id,
                &partition.folders.input,
                &partition.folders.output,
                path,
            )?;
            Ok(Page {
                row_sets: facts,
                report: None,
                next: Next::End,
            })
        }
    }
}

/// @brief Closes a query handle. Calls that still use it are stopped, as by `facts_close`.
/// @param query Query handle to close.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_CALLS_RUNNING Calls were still running. The query is closed anyway.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `query` is invalid, closed, or a parent was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_close(
    query: FactsQuery,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        // Bypass `guard::call_engine` and recover poisoned mutexes so closing a child of a
        // poisoned engine still cleans up its handle.
        let handle = lock_recover(&QUERIES)
            .get(query.id)
            .ok_or_else(|| Failure::invalid_handle(CLOSED_QUERY))?;
        if handle.partition.is_closed() {
            return Err(Failure::invalid_handle(CLOSED_QUERY));
        }
        let stopped = handle
            .gate
            .close()
            .ok_or_else(|| Failure::invalid_handle(CLOSED_QUERY))?;
        handle.gate.wait_until_idle();

        lock_recover(&handle.partition.engine.state)
            .queries
            .retain(|child| child.id != query.id);
        let _ = lock_recover(&QUERIES).remove(query.id);
        stopped.refuse("Calls were still running when their query was closed")
    })
}

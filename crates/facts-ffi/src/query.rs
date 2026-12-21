//! Filter builders and paginated current-facts queries.

use std::mem::MaybeUninit;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use facts_core::{
    Filter, Fingerprint, Keep, KindId, Property, PropertyId, PropertyRole, PropertyType, Schema,
    Timestamp, Value,
};

use crate::data::FactsData;
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{
    ActiveGate, FactsCancel, FactsEngine, FactsPartition, FactsQuery, QUERIES, QueryHandle,
    QueryState, get_cancel_flag, get_engine, get_partition, get_query, lock, lock_recover,
};
use crate::types::{FactsHash, FactsTimestamp, text_as_bytes, text_as_str};

/// Postfix filter expression owned by the caller and freed with `facts_filter_free`.
pub struct FactsFilter {
    schema: Schema,
    kind: KindId,
    stack: Vec<Filter>,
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
    fn property(&self, property: u32) -> Result<&Property, Failure> {
        let kind_index = usize::try_from(self.kind.0)
            .ok()
            .ok_or_else(|| Failure::invalid_argument("Kind index is out of range"))?;
        let kind = self
            .schema
            .kinds()
            .get(kind_index)
            .ok_or_else(|| Failure::invalid_argument("Kind index is out of range"))?;
        let prop_index = usize::try_from(property)
            .ok()
            .ok_or_else(|| Failure::invalid_argument("Property index is out of range"))?;
        kind.properties
            .get(prop_index)
            .ok_or_else(|| Failure::invalid_argument("Property index is out of range"))
    }
}

/// @brief Creates an empty postfix filter for `kind` on `engine`.
/// @param engine Open engine handle.
/// @param kind Fact kind number to filter.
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
    kind: u32,
    filter: Option<&mut MaybeUninit<*mut FactsFilter>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let filter_out = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let engine = get_engine(engine)?;
        guard::call_engine(&engine, || {
            let _guard = engine.gate.enter("Invalid or closed engine handle")?;
            let schema = {
                let state = lock(&engine.state)?;
                let core_engine = state.engine()?;
                let kind_index = usize::try_from(kind)
                    .ok()
                    .ok_or_else(|| Failure::invalid_argument("`kind` is out of range"))?;
                if kind_index >= core_engine.schema().kinds().len() {
                    return Err(Failure::invalid_argument("`kind` is out of range"));
                }
                core_engine.schema().clone()
            };
            let created = Box::new(FactsFilter {
                schema,
                kind: KindId(kind),
                stack: Vec::new(),
            });
            filter_out.write(Box::into_raw(created));
            Ok(())
        })
    })
}

/// @brief Pushes an equality condition for an integer or boolean property onto `filter`.
/// @param filter Filter to update.
/// @param property Property number.
/// @param value Integer value, or 0 or 1 for a boolean property.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, type, or boolean value.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_integer(
    filter: Option<&mut FactsFilter>,
    property: u32,
    value: i64,
) -> FactsErrorCode {
    guard::call_code(|| {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let prop = filter.property(property)?;
        let typed = match (prop.property_type, prop.keep) {
            (PropertyType::Integer, Keep::Value) => Value::Integer(value),
            (PropertyType::Boolean, Keep::Value) => match value {
                0 => Value::Boolean(false),
                1 => Value::Boolean(true),
                _ => {
                    return Err(Failure::invalid_argument(
                        "Boolean filter value must be 0 or 1",
                    ));
                }
            },
            (
                PropertyType::Integer
                | PropertyType::Timestamp
                | PropertyType::Boolean
                | PropertyType::Text
                | PropertyType::Bytes
                | PropertyType::File,
                _,
            ) => {
                return Err(Failure::invalid_argument(
                    "Property does not accept an integer filter",
                ));
            }
        };
        let fp = Fingerprint::of(typed)
            .ok_or_else(|| Failure::internal("missing fingerprint for integer value".to_owned()))?;
        filter
            .stack
            .push(Filter::Equals(PropertyId(property), Some(fp)));
        Ok(())
    })
}

/// @brief Pushes an equality condition for a timestamp property onto `filter`.
/// @param filter Filter to update.
/// @param property Property number.
/// @param value Timestamp value.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, or type.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_timestamp(
    filter: Option<&mut FactsFilter>,
    property: u32,
    value: FactsTimestamp,
) -> FactsErrorCode {
    guard::call_code(|| {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let prop = filter.property(property)?;
        if (prop.property_type, prop.keep) != (PropertyType::Timestamp, Keep::Value) {
            return Err(Failure::invalid_argument(
                "Property does not accept a timestamp filter",
            ));
        }
        let fp = Fingerprint::of(Value::Timestamp(Timestamp(value.ticks))).ok_or_else(|| {
            Failure::internal("missing fingerprint for timestamp value".to_owned())
        })?;
        filter
            .stack
            .push(Filter::Equals(PropertyId(property), Some(fp)));
        Ok(())
    })
}

/// @brief Pushes an equality condition for a text or bytes property onto `filter`.
/// @param filter Filter to update.
/// @param property Property number.
/// @param value UTF-8 text for a text property, or arbitrary bytes for a bytes property.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, type, or UTF-8.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_text(
    filter: Option<&mut FactsFilter>,
    property: u32,
    value: FactsText,
) -> FactsErrorCode {
    guard::call_code(|| {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let prop = filter.property(property)?;
        let fp = match (prop.property_type, prop.keep) {
            (PropertyType::Text, Keep::Value) => {
                // SAFETY: C callers pass a readable `FactsText` valid for the call.
                let text = unsafe {
                    text_as_str(value, "`value.data` is NULL", "`value` is not valid UTF-8")
                }?;
                Fingerprint::of(Value::Text(text))
            }
            (PropertyType::Bytes, Keep::Value) => {
                // SAFETY: C callers pass a readable `FactsText` valid for the call.
                let bytes = unsafe { text_as_bytes(value, "`value.data` is NULL") }?;
                Fingerprint::of(Value::Bytes(bytes))
            }
            (
                PropertyType::Integer
                | PropertyType::Timestamp
                | PropertyType::Boolean
                | PropertyType::Text
                | PropertyType::Bytes
                | PropertyType::File,
                _,
            ) => {
                return Err(Failure::invalid_argument(
                    "Property does not accept a text or bytes filter",
                ));
            }
        }
        .ok_or_else(|| Failure::internal("missing fingerprint for text value".to_owned()))?;
        filter
            .stack
            .push(Filter::Equals(PropertyId(property), Some(fp)));
        Ok(())
    })
}

/// @brief Pushes an equality condition for a hash or file property onto `filter`.
/// @param filter Filter to update.
/// @param property Property number.
/// @param value Hash to compare against.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, or type.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_hash(
    filter: Option<&mut FactsFilter>,
    property: u32,
    value: Option<&FactsHash>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let value = value.ok_or_else(|| Failure::invalid_argument("`value` is NULL"))?;
        let prop = filter.property(property)?;
        let accepts = prop.keep == Keep::Hash || prop.property_type == PropertyType::File;
        if !accepts {
            return Err(Failure::invalid_argument(
                "Property does not accept a hash filter",
            ));
        }
        let fp = Fingerprint::from_bytes(&value.bytes)
            .ok_or_else(|| Failure::internal("hash bytes exceeded fingerprint limit".to_owned()))?;
        filter
            .stack
            .push(Filter::Equals(PropertyId(property), Some(fp)));
        Ok(())
    })
}

/// @brief Pushes an equality condition for a fingerprint or value text/bytes property onto `filter`.
/// @param filter Filter to update.
/// @param property Property number.
/// @param value Fingerprint bytes (at most 32 bytes).
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, type, or length over 32.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_fingerprint(
    filter: Option<&mut FactsFilter>,
    property: u32,
    value: FactsText,
) -> FactsErrorCode {
    guard::call_code(|| {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let prop = filter.property(property)?;
        let accepts = prop.keep == Keep::Fingerprint
            || (matches!(prop.property_type, PropertyType::Text | PropertyType::Bytes)
                && prop.keep == Keep::Value);
        if !accepts {
            return Err(Failure::invalid_argument(
                "Property does not accept a fingerprint filter",
            ));
        }
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let bytes = unsafe { text_as_bytes(value, "`value.data` is NULL") }?;
        let fp = Fingerprint::from_bytes(bytes).ok_or_else(|| {
            Failure::invalid_argument("Fingerprint length must be at most 32 bytes")
        })?;
        filter
            .stack
            .push(Filter::Equals(PropertyId(property), Some(fp)));
        Ok(())
    })
}

/// @brief Pushes a condition matching rows where an optional `property` is missing.
/// @param filter Filter to update.
/// @param property Property number of an optional property.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, or non-optional property.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_missing(
    filter: Option<&mut FactsFilter>,
    property: u32,
) -> FactsErrorCode {
    guard::call_code(|| {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let prop = filter.property(property)?;
        if prop.role != PropertyRole::Optional {
            return Err(Failure::invalid_argument(
                "Cannot filter for missing on a non-optional property",
            ));
        }
        filter
            .stack
            .push(Filter::Equals(PropertyId(property), None));
        Ok(())
    })
}

/// @brief Replaces the top two filter conditions with their logical conjunction.
/// @param filter Filter to update.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `filter` is NULL or has fewer than two conditions.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_and(filter: Option<&mut FactsFilter>) -> FactsErrorCode {
    guard::call_code(|| combine_top_two(filter, Filter::And))
}

/// @brief Replaces the top two filter conditions with their logical disjunction.
/// @param filter Filter to update.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `filter` is NULL or has fewer than two conditions.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_or(filter: Option<&mut FactsFilter>) -> FactsErrorCode {
    guard::call_code(|| combine_top_two(filter, Filter::Or))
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
    let right = filter
        .stack
        .pop()
        .ok_or_else(|| Failure::internal("missing right filter operand".to_owned()))?;
    let left = filter
        .stack
        .pop()
        .ok_or_else(|| Failure::internal("missing left filter operand".to_owned()))?;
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
/// @param kind Fact kind number to query.
/// @param filter Optional filter built for `kind` on the same engine, or NULL.
/// @param[out] query Receives the opened query handle.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, kind, or malformed filter.
/// @retval FACTS_ERROR_INVALID_HANDLE `partition` is invalid or closed.
/// @retval FACTS_ERROR_NEEDS_MIGRATION `facts_migrate` has not been called yet.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_query_current(
    partition: FactsPartition,
    kind: u32,
    filter: Option<&FactsFilter>,
    query: Option<&mut MaybeUninit<FactsQuery>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let query_out = query.ok_or_else(|| Failure::invalid_argument("`query` is NULL"))?;
        let partition_handle_id = partition.id;
        let partition = get_partition(partition)?;
        guard::call_engine(&partition.engine, || {
            let _partition_guard = partition.gate.enter("Invalid or closed partition handle")?;
            let _engine_guard = partition
                .engine
                .gate
                .enter("Invalid or closed partition handle")?;
            let kind_id = KindId(kind);

            let cloned_filter = {
                let state = lock(&partition.engine.state)?;
                let core_engine = state.engine()?;
                if core_engine.needs_migration() {
                    return Err(Failure::new(
                        FactsErrorCode::FactsErrorNeedsMigration,
                        "The database needs migration",
                    ));
                }
                let kind_index = usize::try_from(kind)
                    .ok()
                    .ok_or_else(|| Failure::invalid_argument("`kind` is out of range"))?;
                if kind_index >= core_engine.schema().kinds().len() {
                    return Err(Failure::invalid_argument("`kind` is out of range"));
                }
                if let Some(f) = filter {
                    if f.kind != kind_id {
                        return Err(Failure::invalid_argument(
                            "Filter was created for a different kind",
                        ));
                    }
                    if f.schema != *core_engine.schema() {
                        return Err(Failure::invalid_argument(
                            "Filter schema does not match engine schema",
                        ));
                    }
                    if f.stack.len() != 1 {
                        return Err(Failure::invalid_argument(
                            "Filter must contain exactly one combined expression",
                        ));
                    }
                    f.stack.first().map(clone_filter)
                } else {
                    None
                }
            };

            let engine = Arc::clone(&partition.engine);
            let handle = Arc::new(QueryHandle {
                partition: Arc::clone(&partition),
                kind: kind_id,
                filter: cloned_filter,
                gate: ActiveGate::new(),
                state: Mutex::new(QueryState {
                    next_after: None,
                    done: false,
                }),
            });
            let handle_ref = Arc::clone(&handle);
            let id = lock(&QUERIES)?.insert(handle)?;
            {
                let mut state = lock(&engine.state)?;
                if !state.open {
                    drop(state);
                    let _ = lock(&QUERIES)?.remove(id);
                    return Err(Failure::invalid_handle("Invalid or closed handle"));
                }
                state
                    .child_queries
                    .push((id, partition_handle_id, handle_ref));
            }
            query_out.write(FactsQuery { id });
            Ok(())
        })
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
/// @retval FACTS_ERROR_NEEDS_MIGRATION `facts_migrate` has not been called yet.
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
        guard::call_engine(&handle.partition.engine, || {
            let _query_guard = handle.gate.enter("Invalid or closed query handle")?;
            let _partition_guard = handle
                .partition
                .gate
                .enter("Invalid or closed query handle")?;
            let _engine_guard = handle
                .partition
                .engine
                .gate
                .enter("Invalid or closed query handle")?;
            let cancel_flag = get_cancel_flag(cancel)?;
            let default_cancel = AtomicBool::new(false);
            let flag = cancel_flag.as_deref().unwrap_or(&default_cancel);

            let mut query_state = lock(&handle.state)?;
            if query_state.done {
                data_out.write(std::ptr::null_mut());
                return Ok(());
            }

            let (page, kind_schema) = {
                let mut engine_state = lock(&handle.partition.engine.state)?;
                let core_engine = engine_state.engine_mut()?;
                let kind_index = usize::try_from(handle.kind.0)
                    .map_err(|err| Failure::internal(format!("kind id overflow: {err}")))?;
                let kind_schema = core_engine
                    .schema()
                    .kinds()
                    .get(kind_index)
                    .cloned()
                    .ok_or_else(|| {
                        Failure::internal("query kind missing from schema".to_owned())
                    })?;
                let page = core_engine.current_page(
                    handle.partition.partition_id,
                    handle.kind,
                    handle.filter.as_ref(),
                    query_state.next_after,
                    max_rows,
                    flag,
                )?;
                (page, kind_schema)
            };

            if page.facts.is_empty() && page.next_after.is_none() {
                query_state.done = true;
                data_out.write(std::ptr::null_mut());
                return Ok(());
            }

            query_state.next_after = page.next_after;
            if page.next_after.is_none() {
                query_state.done = true;
            }
            let wrapped = Box::new(FactsData::from_page(
                page.facts,
                kind_schema,
                &handle.partition,
            ));
            data_out.write(Box::into_raw(wrapped));
            Ok(())
        })
    })
}

/// @brief Closes a query handle.
/// @param query Query handle to close.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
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
            .ok_or_else(|| Failure::invalid_handle("Invalid or closed query handle"))?;
        if handle.partition.gate.is_closing_recover()
            || handle.partition.engine.gate.is_closing_recover()
        {
            return Err(Failure::invalid_handle("Invalid or closed query handle"));
        }
        if !handle.gate.begin_close_recover() {
            return Err(Failure::invalid_handle("Invalid or closed query handle"));
        }
        handle.gate.wait_idle_recover();
        let _ = lock_recover(&QUERIES).remove(query.id);
        {
            let mut state = lock_recover(&handle.partition.engine.state);
            state.child_queries.retain(|&(id, _, _)| id != query.id);
        }
        Ok(())
    })
}

fn clone_filter(filter: &Filter) -> Filter {
    match filter {
        Filter::Equals(prop, fp) => Filter::Equals(*prop, *fp),
        Filter::And(left, right) => {
            Filter::And(Box::new(clone_filter(left)), Box::new(clone_filter(right)))
        }
        Filter::Or(left, right) => {
            Filter::Or(Box::new(clone_filter(left)), Box::new(clone_filter(right)))
        }
    }
}

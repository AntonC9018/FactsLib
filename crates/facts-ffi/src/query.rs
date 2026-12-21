//! Filter builders and paginated current-facts queries.

use std::mem::MaybeUninit;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use facts_core::{
    Filter, Fingerprint, Keep, KindId, Property, PropertyId, PropertyRole, PropertyType, Schema,
    Value,
};

use crate::data::FactsData;
use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{
    ActiveGate, FactsCancel, FactsEngine, FactsPartition, FactsQuery, QUERIES, QueryHandle,
    QueryState, get_cancel_flag, get_engine, get_partition, get_query, lock, lock_recover,
};
use crate::types::{FactsHash, FactsTimestamp, integer_value, text_as_fingerprint, text_value};

/// SQLite refuses expressions nested more than 1000 deep, and each condition can add a level. The
/// limit also keeps code that recurses through a filter from overflowing the stack.
const MAX_CONDITIONS: usize = 900;

/// Postfix filter expression owned by the caller and freed with `facts_filter_free`.
pub struct FactsFilter {
    schema: Arc<Schema>,
    kind: KindId,
    stack: Vec<Filter>,
    /// Counts the combined conditions too.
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
    fn property(&self, property: u32) -> Result<&Property, Failure> {
        self.schema
            .kind(self.kind)
            .and_then(|kind| kind.property(PropertyId(property)))
            .ok_or_else(|| Failure::invalid_property("Property index is out of range", property))
    }

    fn push_equals(&mut self, property: u32, value: Value<'_>) -> Result<(), Failure> {
        if self.condition_count == MAX_CONDITIONS {
            return Err(Failure::invalid_argument(
                "A filter can have at most 900 conditions",
            ));
        }
        self.condition_count = self.condition_count.saturating_add(1);
        // The fingerprint is `None` only for a missing value, which is how a filter finds those.
        self.stack
            .push(Filter::Equals(PropertyId(property), Fingerprint::of(value)));
        Ok(())
    }
}

/// @brief Creates an empty postfix filter for `kind` on `engine`. It can have 900 conditions.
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
                if core_engine.schema().kind(KindId(kind)).is_none() {
                    return Err(Failure::invalid_argument("`kind` is out of range"));
                }
                Arc::clone(core_engine.schema())
            };
            let created = Box::new(FactsFilter {
                schema,
                kind: KindId(kind),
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
/// @param property Property number.
/// @param value Integer value, or 0 or 1 for a boolean property.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, type, or boolean value.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_integer(
    filter: Option<&mut FactsFilter>,
    property: u32,
    value: i64,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let value = integer_value(property, filter.property(property)?.property_type, value)?;
        filter.push_equals(property, value)
    })
}

/// @brief Pushes an equality condition for a timestamp property onto `filter`.
/// @param filter Filter to update.
/// @param property Property number.
/// @param value Timestamp value.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, or type, or too many conditions.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_timestamp(
    filter: Option<&mut FactsFilter>,
    property: u32,
    value: FactsTimestamp,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let prop = filter.property(property)?;
        if prop.property_type != PropertyType::Timestamp {
            return Err(Failure::invalid_property(
                "Property does not accept a timestamp filter",
                property,
            ));
        }
        filter.push_equals(property, Value::Timestamp(value.into()))
    })
}

/// @brief Pushes an equality condition for a text or bytes property onto `filter`.
/// @param filter Filter to update.
/// @param property Property number.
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
    property: u32,
    value: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let prop = filter.property(property)?;
        if prop.keep != Keep::Value {
            return Err(Failure::invalid_property(
                "Property keeps no text or bytes to compare with",
                property,
            ));
        }
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let value = unsafe { text_value(property, prop.property_type, value) }?;
        filter.push_equals(property, value)
    })
}

/// @brief Pushes an equality condition for a hash or file property onto `filter`.
/// @param filter Filter to update.
/// @param property Property number.
/// @param value Hash to compare against.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, or type, or too many conditions.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_hash(
    filter: Option<&mut FactsFilter>,
    property: u32,
    value: Option<&FactsHash>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let value = value.ok_or_else(|| Failure::invalid_argument("`value` is NULL"))?;
        let prop = filter.property(property)?;
        let accepts = prop.keep == Keep::Hash || prop.property_type == PropertyType::File;
        if !accepts {
            return Err(Failure::invalid_property(
                "Property does not accept a hash filter",
                property,
            ));
        }
        filter.push_equals(property, Value::Hash((*value).into()))
    })
}

/// @brief Pushes an equality condition for a fingerprint or value text/bytes property onto `filter`.
/// @param filter Filter to update.
/// @param property Property number.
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
    property: u32,
    value: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let filter = filter.ok_or_else(|| Failure::invalid_argument("`filter` is NULL"))?;
        let prop = filter.property(property)?;
        let accepts = prop.keep == Keep::Fingerprint
            || (matches!(prop.property_type, PropertyType::Text | PropertyType::Bytes)
                && prop.keep == Keep::Value);
        if !accepts {
            return Err(Failure::invalid_property(
                "Property does not accept a fingerprint filter",
                property,
            ));
        }
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let fingerprint = unsafe { text_as_fingerprint(value) }?;
        filter.push_equals(property, Value::Fingerprint(fingerprint))
    })
}

/// @brief Pushes a condition matching rows where an optional `property` is missing.
/// @param filter Filter to update.
/// @param property Property number of an optional property.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, property, or non-optional property, or too
/// many conditions.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_filter_missing(
    filter: Option<&mut FactsFilter>,
    property: u32,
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
                let schema = core_engine.schema();
                if schema.kind(kind_id).is_none() {
                    return Err(Failure::invalid_argument("`kind` is out of range"));
                }
                if let Some(f) = filter {
                    if f.kind != kind_id {
                        return Err(Failure::invalid_argument(
                            "Filter was created for a different kind",
                        ));
                    }
                    if !Arc::ptr_eq(&f.schema, schema) && f.schema != *schema {
                        return Err(Failure::invalid_argument(
                            "Filter schema does not match engine schema",
                        ));
                    }
                    if f.stack.len() != 1 {
                        return Err(Failure::invalid_argument(
                            "Filter must contain exactly one combined expression",
                        ));
                    }
                    f.stack.first().cloned()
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

            let (page, schema) = {
                let mut engine_state = lock(&handle.partition.engine.state)?;
                let core_engine = engine_state.engine_mut()?;
                let page = core_engine.current_page(
                    handle.partition.partition_id,
                    handle.kind,
                    handle.filter.as_ref(),
                    query_state.next_after,
                    max_rows,
                    flag,
                )?;
                (page, Arc::clone(core_engine.schema()))
            };

            if page.facts.is_empty() && page.next_after.is_none() {
                query_state.done = true;
                data_out.write(std::ptr::null_mut());
                return Ok(());
            }

            let next_after = page.next_after;
            let wrapped = Box::new(FactsData::from_page(
                page.facts,
                schema,
                handle.kind,
                handle.partition.folder_roots.clone(),
                Arc::clone(&handle.partition.engine),
            )?);
            query_state.next_after = next_after;
            if next_after.is_none() {
                query_state.done = true;
            }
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
        if handle.partition.gate.is_closing() || handle.partition.engine.gate.is_closing() {
            return Err(Failure::invalid_handle("Invalid or closed query handle"));
        }
        if !handle.gate.begin_close() {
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

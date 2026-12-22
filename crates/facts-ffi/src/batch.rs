//! Batch builder functions for passing facts and keys into the engine.

use std::mem::MaybeUninit;
use std::sync::Arc;

use facts_core::{
    FactBatch, Hash, KindId, PropertyId, PropertyType, RowKind, Schema, Timestamp, Value,
    ValueError,
};

use crate::error::{FactsError, FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{FactsEngine, get_engine, lock};
use crate::types::{
    FACTS_PARTITION_KEY, FactsFile, FactsHash, FactsTimestamp, integer_value, text_as_fingerprint,
    text_as_str, text_value,
};

/// Facts or partition keys built by the caller and freed with `facts_batch_free`.
pub struct FactsBatch {
    pub(crate) inner: FactBatch,
    schema: Arc<Schema>,
}

impl std::fmt::Debug for FactsBatch {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("FactsBatch").finish_non_exhaustive()
    }
}

/// @brief Creates an empty batch using the schema of `engine`.
/// @param engine Open engine handle.
/// @param[out] batch Receives the new batch pointer. Caller frees it with `facts_batch_free`.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE `engine` is invalid or closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_batch_create(
    engine: FactsEngine,
    batch: Option<&mut MaybeUninit<*mut FactsBatch>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let batch = batch.ok_or_else(|| Failure::invalid_argument("`batch` is NULL"))?;
        let engine = get_engine(engine)?;
        guard::call_engine(&engine, || {
            let _guard = engine.gate.enter("Invalid or closed engine handle")?;
            let state = lock(&engine.state)?;
            let schema = Arc::clone(state.engine()?.schema());
            let created = Box::new(FactsBatch {
                inner: FactBatch::new(&schema),
                schema,
            });
            batch.write(Box::into_raw(created));
            Ok(())
        })
    })
}

/// @brief Starts a new row in `batch`. Properties not set remain missing.
/// @param batch Batch to append a row to.
/// @param kind Fact kind number, or `FACTS_PARTITION_KEY`.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL or `kind` does not exist in the schema.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_batch_add(
    batch: Option<&mut FactsBatch>,
    kind: u32,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let batch = batch.ok_or_else(|| Failure::invalid_argument("`batch` is NULL"))?;
        let row_kind = if kind == FACTS_PARTITION_KEY {
            RowKind::PartitionKey
        } else {
            RowKind::Kind(KindId(kind))
        };
        batch.inner.add(row_kind).map_err(refused_by_batch)
    })
}

/// @brief Sets an integer or boolean property on the last row of `batch`.
/// @param batch Batch to update.
/// @param property Property number on the current row's kind.
/// @param value Integer value, or 0 or 1 for a boolean property.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row, property, type, or boolean value.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_batch_set_integer(
    batch: Option<&mut FactsBatch>,
    property: u32,
    value: i64,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let batch = batch.ok_or_else(|| Failure::invalid_argument("`batch` is NULL"))?;
        let value = integer_value(property, last_row_property_type(batch, property)?, value)?;
        set_value(batch, property, value)
    })
}

/// @brief Sets a timestamp property on the last row of `batch`.
/// @param batch Batch to update.
/// @param property Property number on the current row's kind.
/// @param value Timestamp in 100 ns ticks since 1970 UTC.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row, property, or type.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_batch_set_timestamp(
    batch: Option<&mut FactsBatch>,
    property: u32,
    value: FactsTimestamp,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let batch = batch.ok_or_else(|| Failure::invalid_argument("`batch` is NULL"))?;
        set_value(batch, property, Value::Timestamp(Timestamp(value.ticks)))
    })
}

/// @brief Sets a text or bytes property on the last row of `batch`.
/// @param batch Batch to update.
/// @param property Property number on the current row's kind.
/// @param value UTF-8 text for a text property, or arbitrary bytes for a bytes property.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row, property, type, or UTF-8.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_batch_set_text(
    batch: Option<&mut FactsBatch>,
    property: u32,
    value: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let batch = batch.ok_or_else(|| Failure::invalid_argument("`batch` is NULL"))?;
        let property_type = last_row_property_type(batch, property)?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let value = unsafe { text_value(property, property_type, value) }?;
        set_value(batch, property, value)
    })
}

/// @brief Sets a hash property on the last row of `batch`.
/// @param batch Batch to update.
/// @param property Property number on the current row's kind.
/// @param value Hash value to copy into the batch.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row, property, or type.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_batch_set_hash(
    batch: Option<&mut FactsBatch>,
    property: u32,
    value: Option<&FactsHash>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let batch = batch.ok_or_else(|| Failure::invalid_argument("`batch` is NULL"))?;
        let value = value.ok_or_else(|| Failure::invalid_argument("`value` is NULL"))?;
        set_value(batch, property, Value::Hash(Hash(value.bytes)))
    })
}

/// @brief Sets a fingerprint property on the last row of `batch`.
/// @param batch Batch to update.
/// @param property Property number on the current row's kind.
/// @param value Fingerprint bytes (at most 32 bytes).
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row, property, type, or length over 32.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_batch_set_fingerprint(
    batch: Option<&mut FactsBatch>,
    property: u32,
    value: FactsText,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let batch = batch.ok_or_else(|| Failure::invalid_argument("`batch` is NULL"))?;
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let fingerprint = unsafe { text_as_fingerprint(value) }?;
        set_value(batch, property, Value::Fingerprint(fingerprint))
    })
}

/// @brief Sets a file property on the last row of `batch`.
/// @param batch Batch to update.
/// @param property Property number on the current row's kind.
/// @param folder Declared input folder name, or empty for a file written by a job.
/// @param path File path relative to `folder`.
/// @param file File size, modification time, and hash.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row, property, type, path, or UTF-8.
/// @retval FACTS_ERROR_INVALID_VALUE `folder` is not declared, or the size is negative.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_batch_set_file(
    batch: Option<&mut FactsBatch>,
    property: u32,
    folder: FactsText,
    path: FactsText,
    file: Option<&FactsFile>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let batch = batch.ok_or_else(|| Failure::invalid_argument("`batch` is NULL"))?;
        let file = file.ok_or_else(|| Failure::invalid_argument("`file` is NULL"))?;
        let folder = if folder.length == 0 {
            None
        } else {
            // SAFETY: C callers pass a readable `FactsText` valid for the call.
            let name = unsafe {
                text_as_str(
                    folder,
                    "`folder.data` is NULL",
                    "`folder` is not valid UTF-8",
                )
            }?;
            let declared = batch.schema.input_folders();
            if !declared.iter().any(|folder| folder == name) {
                return Err(Failure::invalid_value(format!(
                    "undeclared input folder '{name}'"
                )));
            }
            Some(name)
        };
        // SAFETY: C callers pass a readable `FactsText` valid for the call.
        let path =
            unsafe { text_as_str(path, "`path.data` is NULL", "`path` is not valid UTF-8") }?;
        crate::files::validate_relative_path(path)?;
        if file.size < 0 {
            return Err(Failure::invalid_value(
                "file size must not be negative".to_owned(),
            ));
        }
        set_value(
            batch,
            property,
            Value::File {
                folder,
                path,
                meta: (*file).into(),
            },
        )
    })
}

/// @brief Removes all rows from `batch`. Passing NULL does nothing.
/// @param batch Batch to clear, or NULL.
#[unsafe(no_mangle)]
pub extern "C" fn facts_batch_clear(batch: Option<&mut FactsBatch>) {
    if let Some(batch) = batch {
        batch.inner.clear();
    }
}

/// @brief Frees a batch created by `facts_batch_create`. Passing NULL does nothing.
/// @param batch Batch to free, or NULL.
///
/// # Safety
/// `batch` must be NULL or a live pointer returned by `facts_batch_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_batch_free(batch: *mut FactsBatch) {
    if !batch.is_null() {
        // SAFETY: caller guarantees `batch` was allocated by `facts_batch_create` and is not freed twice.
        let _ = unsafe { Box::from_raw(batch) };
    }
}

fn set_value(batch: &mut FactsBatch, property: u32, value: Value<'_>) -> Result<(), Failure> {
    batch
        .inner
        .set(PropertyId(property), value)
        .map_err(refused_by_batch)
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "map_err passes the error by value"
)]
fn refused_by_batch(error: ValueError) -> Failure {
    Failure::with_detail(
        FactsErrorCode::FactsErrorInvalidArgument,
        "The batch refused the row or value",
        error.to_string(),
    )
}

fn last_row_property_type(batch: &FactsBatch, property: u32) -> Result<PropertyType, Failure> {
    let row_kind = batch
        .inner
        .len()
        .checked_sub(1)
        .and_then(|last_row| batch.inner.row_kind(last_row))
        .ok_or_else(|| Failure::invalid_argument("Batch has no rows"))?;
    let id = PropertyId(property);
    let found = match row_kind {
        RowKind::PartitionKey => batch.schema.partition_properties().get(id.index()),
        RowKind::Kind(kind) => batch.schema.kind(kind).and_then(|kind| kind.property(id)),
    }
    .ok_or_else(|| Failure::invalid_property("Property index is out of range", property))?;
    Ok(found.property_type)
}

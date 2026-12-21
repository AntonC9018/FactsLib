//! Reading facts returned by queries.

use std::mem::MaybeUninit;
use std::path::Path;

use facts_core::{FactBatch, Keep, Kind, Property, PropertyId, PropertyType, Value};

use crate::error::{FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{FolderLookup, PartitionHandle};
use crate::types::{FactsFile, FactsHash, FactsTimestamp, bytes_to_facts_text};

/// Immutable page of query results owned by the caller and freed with `facts_data_free`.
pub struct FactsData {
    batch: FactBatch,
    kind: Kind,
    /// Precomputed full paths for `PropertyType::File` columns, indexed by `[prop_index][row]`.
    full_paths: Vec<Vec<Option<String>>>,
    /// Stable heap buffer backing `Keep::Fingerprint` cell slices.
    fingerprint_bytes: Vec<u8>,
    /// Byte ranges `(start, end)` into `fingerprint_bytes`, indexed by `[prop_index][row]`.
    fingerprint_ranges: Vec<Vec<Option<(usize, usize)>>>,
}

impl std::fmt::Debug for FactsData {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("FactsData").finish_non_exhaustive()
    }
}

impl FactsData {
    pub(crate) fn from_page(batch: FactBatch, kind: Kind, partition: &PartitionHandle) -> Self {
        let mut full_paths = Vec::with_capacity(kind.properties.len());
        let mut fingerprint_bytes = Vec::new();
        let mut fingerprint_ranges = Vec::with_capacity(kind.properties.len());
        for (prop_index, property) in kind.properties.iter().enumerate() {
            let Ok(prop_id) = u32::try_from(prop_index).map(PropertyId) else {
                full_paths.push(Vec::new());
                fingerprint_ranges.push(Vec::new());
                continue;
            };

            if property.property_type == PropertyType::File {
                let mut column_paths = Vec::with_capacity(batch.len());
                for row in 0..batch.len() {
                    let resolved = match batch.get(row, prop_id) {
                        Some(Value::File {
                            folder: Some(folder_name),
                            path,
                            ..
                        }) => match partition.find_folder(folder_name) {
                            FolderLookup::Configured(root) => Some(join_full_path(root, path)),
                            FolderLookup::Undeclared | FolderLookup::Unconfigured => None,
                        },
                        Some(
                            Value::File { folder: None, .. }
                            | Value::Missing
                            | Value::Integer(_)
                            | Value::Timestamp(_)
                            | Value::Boolean(_)
                            | Value::Text(_)
                            | Value::Bytes(_)
                            | Value::Hash(_)
                            | Value::Fingerprint(_),
                        )
                        | None => None,
                    };
                    column_paths.push(resolved);
                }
                full_paths.push(column_paths);
            } else {
                full_paths.push(Vec::new());
            }

            if property.keep == Keep::Fingerprint {
                let mut column_ranges = Vec::with_capacity(batch.len());
                for row in 0..batch.len() {
                    let range = match batch.get(row, prop_id) {
                        Some(Value::Fingerprint(fp)) => {
                            let start = fingerprint_bytes.len();
                            fingerprint_bytes.extend_from_slice(fp.as_bytes());
                            let end = fingerprint_bytes.len();
                            Some((start, end))
                        }
                        Some(
                            Value::Missing
                            | Value::Integer(_)
                            | Value::Timestamp(_)
                            | Value::Boolean(_)
                            | Value::Text(_)
                            | Value::Bytes(_)
                            | Value::Hash(_)
                            | Value::File { .. },
                        )
                        | None => None,
                    };
                    column_ranges.push(range);
                }
                fingerprint_ranges.push(column_ranges);
            } else {
                fingerprint_ranges.push(Vec::new());
            }
        }
        Self {
            batch,
            kind,
            full_paths,
            fingerprint_bytes,
            fingerprint_ranges,
        }
    }

    fn cell(
        &self,
        table: u32,
        property: u32,
        row: u32,
    ) -> Result<(&Property, Value<'_>, usize, usize), Failure> {
        if table != 0 {
            return Err(Failure::invalid_argument("`table` is out of range"));
        }
        let prop_index = usize::try_from(property)
            .ok()
            .ok_or_else(|| Failure::invalid_argument("`property` is out of range"))?;
        let prop = self
            .kind
            .properties
            .get(prop_index)
            .ok_or_else(|| Failure::invalid_argument("`property` is out of range"))?;
        let row_index = usize::try_from(row)
            .ok()
            .ok_or_else(|| Failure::invalid_argument("`row` is out of range"))?;
        let value = self
            .batch
            .get(row_index, PropertyId(property))
            .ok_or_else(|| Failure::invalid_argument("`row` is out of range"))?;
        Ok((prop, value, prop_index, row_index))
    }
}

fn join_full_path(root: &str, relative: &str) -> String {
    Path::new(root)
        .join(relative)
        .to_string_lossy()
        .into_owned()
}

/// @brief Returns the number of rows in `table` of `data`.
/// @param data Result data returned by a query.
/// @param table Table index (0 for current facts).
/// @param[out] count Receives the row count.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL or `table` is out of range.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_row_count(
    data: Option<&FactsData>,
    table: u32,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let data = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        let count = count.ok_or_else(|| Failure::invalid_argument("`count` is NULL"))?;
        if table != 0 {
            return Err(Failure::invalid_argument("`table` is out of range"));
        }
        let len = u32::try_from(data.batch.len())
            .map_err(|err| Failure::internal(format!("row count exceeds u32: {err}")))?;
        count.write(len);
        Ok(())
    })
}

/// @brief Reads an integer or boolean value from `data`.
/// @param data Result data returned by a query.
/// @param table Table index (0 for current facts).
/// @param property Property number.
/// @param row Row index.
/// @param[out] value Receives the integer value, or 0 or 1 for a boolean.
/// @param[out] present Receives 1 if present, 0 if missing.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, table, property, row, or type.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_integer(
    data: Option<&FactsData>,
    table: u32,
    property: u32,
    row: u32,
    value: Option<&mut MaybeUninit<i64>>,
    present: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let data = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        let value = value.ok_or_else(|| Failure::invalid_argument("`value` is NULL"))?;
        let present = present.ok_or_else(|| Failure::invalid_argument("`present` is NULL"))?;
        let (prop, cell, _, _) = data.cell(table, property, row)?;
        if !matches!(
            prop.property_type,
            PropertyType::Integer | PropertyType::Boolean
        ) {
            return Err(Failure::invalid_argument(
                "Property is not an integer or boolean",
            ));
        }
        match cell {
            Value::Missing => {
                present.write(0);
            }
            Value::Integer(n) => {
                value.write(n);
                present.write(1);
            }
            Value::Boolean(b) => {
                value.write(i64::from(b));
                present.write(1);
            }
            Value::Timestamp(_)
            | Value::Text(_)
            | Value::Bytes(_)
            | Value::Hash(_)
            | Value::Fingerprint(_)
            | Value::File { .. } => {
                return Err(Failure::internal(
                    "unexpected value type in cell".to_owned(),
                ));
            }
        }
        Ok(())
    })
}

/// @brief Reads a timestamp value from `data`.
/// @param data Result data returned by a query.
/// @param table Table index (0 for current facts).
/// @param property Property number.
/// @param row Row index.
/// @param[out] value Receives the timestamp value.
/// @param[out] present Receives 1 if present, 0 if missing.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, table, property, row, or type.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_timestamp(
    data: Option<&FactsData>,
    table: u32,
    property: u32,
    row: u32,
    value: Option<&mut MaybeUninit<FactsTimestamp>>,
    present: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let data = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        let value = value.ok_or_else(|| Failure::invalid_argument("`value` is NULL"))?;
        let present = present.ok_or_else(|| Failure::invalid_argument("`present` is NULL"))?;
        let (prop, cell, _, _) = data.cell(table, property, row)?;
        if prop.property_type != PropertyType::Timestamp {
            return Err(Failure::invalid_argument("Property is not a timestamp"));
        }
        match cell {
            Value::Missing => {
                present.write(0);
            }
            Value::Timestamp(ts) => {
                value.write(ts.into());
                present.write(1);
            }
            Value::Integer(_)
            | Value::Boolean(_)
            | Value::Text(_)
            | Value::Bytes(_)
            | Value::Hash(_)
            | Value::Fingerprint(_)
            | Value::File { .. } => {
                return Err(Failure::internal(
                    "unexpected value type in cell".to_owned(),
                ));
            }
        }
        Ok(())
    })
}

/// @brief Reads a text or bytes value from `data`. The returned slice stays valid until `data` is freed.
/// @param data Result data returned by a query.
/// @param table Table index (0 for current facts).
/// @param property Property number.
/// @param row Row index.
/// @param[out] value Receives the text or bytes slice.
/// @param[out] present Receives 1 if present, 0 if missing.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, table, property, row, or type.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_text(
    data: Option<&FactsData>,
    table: u32,
    property: u32,
    row: u32,
    value: Option<&mut MaybeUninit<FactsText>>,
    present: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let data = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        let value = value.ok_or_else(|| Failure::invalid_argument("`value` is NULL"))?;
        let present = present.ok_or_else(|| Failure::invalid_argument("`present` is NULL"))?;
        let (prop, cell, _, _) = data.cell(table, property, row)?;
        if !matches!(prop.property_type, PropertyType::Text | PropertyType::Bytes)
            || prop.keep != Keep::Value
        {
            return Err(Failure::invalid_argument(
                "Property is not a text or bytes value",
            ));
        }
        match cell {
            Value::Missing => {
                present.write(0);
            }
            Value::Text(s) => {
                value.write(bytes_to_facts_text(s.as_bytes()));
                present.write(1);
            }
            Value::Bytes(b) => {
                value.write(bytes_to_facts_text(b));
                present.write(1);
            }
            Value::Integer(_)
            | Value::Timestamp(_)
            | Value::Boolean(_)
            | Value::Hash(_)
            | Value::Fingerprint(_)
            | Value::File { .. } => {
                return Err(Failure::internal(
                    "unexpected value type in cell".to_owned(),
                ));
            }
        }
        Ok(())
    })
}

/// @brief Reads a hash value from `data`.
/// @param data Result data returned by a query.
/// @param table Table index (0 for current facts).
/// @param property Property number.
/// @param row Row index.
/// @param[out] value Receives the hash.
/// @param[out] present Receives 1 if present, 0 if missing.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, table, property, row, or type.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_hash(
    data: Option<&FactsData>,
    table: u32,
    property: u32,
    row: u32,
    value: Option<&mut MaybeUninit<FactsHash>>,
    present: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let data = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        let value = value.ok_or_else(|| Failure::invalid_argument("`value` is NULL"))?;
        let present = present.ok_or_else(|| Failure::invalid_argument("`present` is NULL"))?;
        let (prop, cell, _, _) = data.cell(table, property, row)?;
        if prop.keep != Keep::Hash {
            return Err(Failure::invalid_argument("Property is not a hash"));
        }
        match cell {
            Value::Missing => {
                present.write(0);
            }
            Value::Hash(h) => {
                value.write(h.into());
                present.write(1);
            }
            Value::Integer(_)
            | Value::Timestamp(_)
            | Value::Boolean(_)
            | Value::Text(_)
            | Value::Bytes(_)
            | Value::Fingerprint(_)
            | Value::File { .. } => {
                return Err(Failure::internal(
                    "unexpected value type in cell".to_owned(),
                ));
            }
        }
        Ok(())
    })
}

/// @brief Reads a fingerprint value from `data`. The returned slice stays valid until `data` is freed.
/// @param data Result data returned by a query.
/// @param table Table index (0 for current facts).
/// @param property Property number.
/// @param row Row index.
/// @param[out] value Receives the fingerprint bytes.
/// @param[out] present Receives 1 if present, 0 if missing.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, table, property, row, or type.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_fingerprint(
    data: Option<&FactsData>,
    table: u32,
    property: u32,
    row: u32,
    value: Option<&mut MaybeUninit<FactsText>>,
    present: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let data = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        let value = value.ok_or_else(|| Failure::invalid_argument("`value` is NULL"))?;
        let present = present.ok_or_else(|| Failure::invalid_argument("`present` is NULL"))?;
        let (prop, cell, prop_index, row_index) = data.cell(table, property, row)?;
        if prop.keep != Keep::Fingerprint {
            return Err(Failure::invalid_argument("Property is not a fingerprint"));
        }
        match cell {
            Value::Missing => {
                present.write(0);
            }
            Value::Fingerprint(_) => {
                let (start, end) = data
                    .fingerprint_ranges
                    .get(prop_index)
                    .and_then(|col| col.get(row_index))
                    .and_then(|opt| *opt)
                    .ok_or_else(|| {
                        Failure::internal("missing stored fingerprint bytes".to_owned())
                    })?;
                let bytes = data.fingerprint_bytes.get(start..end).ok_or_else(|| {
                    Failure::internal("stored fingerprint range out of bounds".to_owned())
                })?;
                value.write(bytes_to_facts_text(bytes));
                present.write(1);
            }
            Value::Integer(_)
            | Value::Timestamp(_)
            | Value::Boolean(_)
            | Value::Text(_)
            | Value::Bytes(_)
            | Value::Hash(_)
            | Value::File { .. } => {
                return Err(Failure::internal(
                    "unexpected value type in cell".to_owned(),
                ));
            }
        }
        Ok(())
    })
}

/// @brief Reads a file value from `data`. Returned text slices stay valid until `data` is freed.
/// @param data Result data returned by a query.
/// @param table Table index (0 for current facts).
/// @param property Property number.
/// @param row Row index.
/// @param[out] folder Receives the input folder name, or empty for a job-written file.
/// @param[out] path Receives the relative path within the folder.
/// @param[out] full_path Receives the resolved path on disk, or empty if unconfigured.
/// @param[out] file Receives the file size, modification time, and hash.
/// @param[out] present Receives 1 if present, 0 if missing.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, table, property, row, or type.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_file(
    data: Option<&FactsData>,
    table: u32,
    property: u32,
    row: u32,
    folder: Option<&mut MaybeUninit<FactsText>>,
    path: Option<&mut MaybeUninit<FactsText>>,
    full_path: Option<&mut MaybeUninit<FactsText>>,
    file: Option<&mut MaybeUninit<FactsFile>>,
    present: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let data = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        let folder = folder.ok_or_else(|| Failure::invalid_argument("`folder` is NULL"))?;
        let path = path.ok_or_else(|| Failure::invalid_argument("`path` is NULL"))?;
        let full_path =
            full_path.ok_or_else(|| Failure::invalid_argument("`full_path` is NULL"))?;
        let file = file.ok_or_else(|| Failure::invalid_argument("`file` is NULL"))?;
        let present = present.ok_or_else(|| Failure::invalid_argument("`present` is NULL"))?;
        let (prop, cell, prop_index, row_index) = data.cell(table, property, row)?;
        if prop.property_type != PropertyType::File {
            return Err(Failure::invalid_argument("Property is not a file"));
        }
        match cell {
            Value::Missing => {
                present.write(0);
            }
            Value::File {
                folder: file_folder,
                path: file_path,
                meta,
            } => {
                folder.write(match file_folder {
                    Some(name) => bytes_to_facts_text(name.as_bytes()),
                    None => bytes_to_facts_text(&[]),
                });
                path.write(bytes_to_facts_text(file_path.as_bytes()));
                let resolved = data
                    .full_paths
                    .get(prop_index)
                    .and_then(|col| col.get(row_index))
                    .and_then(Option::as_deref)
                    .unwrap_or("");
                full_path.write(bytes_to_facts_text(resolved.as_bytes()));
                file.write(meta.into());
                present.write(1);
            }
            Value::Integer(_)
            | Value::Timestamp(_)
            | Value::Boolean(_)
            | Value::Text(_)
            | Value::Bytes(_)
            | Value::Hash(_)
            | Value::Fingerprint(_) => {
                return Err(Failure::internal(
                    "unexpected value type in cell".to_owned(),
                ));
            }
        }
        Ok(())
    })
}

/// @brief Frees result data returned by a query. Passing NULL does nothing.
/// @param data Result data to free, or NULL.
///
/// # Safety
/// `data` must be NULL or a live pointer returned by a query function.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn facts_data_free(data: *mut FactsData) {
    if !data.is_null() {
        // SAFETY: caller guarantees `data` was allocated by a query function and is not freed twice.
        let _ = unsafe { Box::from_raw(data) };
    }
}

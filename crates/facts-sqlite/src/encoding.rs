//! Key encoding, value serialization, integrity hashing, and filter SQL compilation.

use std::fmt::Write as _;

use facts_core::{
    BatchRow, DatabaseError, FileMeta, Filter, Fingerprint, Hash, Hasher, Keep, Kind, Property,
    PropertyId, PropertyRole, PropertyType, StoredValue, Timestamp, Value,
};
use rusqlite::Row;
use rusqlite::types::{Value as SqlValue, ValueRef};

use crate::schema_sql::damaged;

const HASH_VERSION_TAG: &[u8] = b"facts-version-v1\0";
const HASH_LEN: usize = 32;
const FINGERPRINT_MAX_LEN: usize = 32;

#[derive(Debug, Clone, Copy)]
pub(crate) struct VersionMeta<'a> {
    pub(crate) version_id: i64,
    pub(crate) fact_id: i64,
    pub(crate) partition_id: i64,
    pub(crate) retracted: bool,
    pub(crate) note: &'a str,
    pub(crate) recorded_at: i64,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum VersionField<'a> {
    Missing,
    Integer(i64),
    Timestamp(Timestamp),
    Boolean(bool),
    Text {
        text: &'a str,
        fp: Fingerprint,
    },
    Bytes {
        bytes: &'a [u8],
        fp: Fingerprint,
    },
    Hash(Hash),
    Fingerprint(Fingerprint),
    File {
        folder: Option<&'a str>,
        path: &'a str,
        size: i64,
        modified_at: Timestamp,
        hash: Hash,
    },
}

#[derive(Debug)]
pub(crate) enum OwnedField {
    Missing,
    Integer(i64),
    Timestamp(Timestamp),
    Boolean(bool),
    Text {
        text: String,
        fp: Fingerprint,
    },
    Bytes {
        bytes: Vec<u8>,
        fp: Fingerprint,
    },
    Hash(Hash),
    Fingerprint(Fingerprint),
    File {
        folder: Option<String>,
        path: String,
        size: i64,
        modified_at: Timestamp,
        hash: Hash,
    },
}

impl OwnedField {
    pub(crate) fn as_field(&self) -> VersionField<'_> {
        match self {
            Self::Missing => VersionField::Missing,
            Self::Integer(n) => VersionField::Integer(*n),
            Self::Timestamp(t) => VersionField::Timestamp(*t),
            Self::Boolean(b) => VersionField::Boolean(*b),
            Self::Text { text, fp } => VersionField::Text { text, fp: *fp },
            Self::Bytes { bytes, fp } => VersionField::Bytes { bytes, fp: *fp },
            Self::Hash(h) => VersionField::Hash(*h),
            Self::Fingerprint(fp) => VersionField::Fingerprint(*fp),
            Self::File {
                folder,
                path,
                size,
                modified_at,
                hash,
            } => VersionField::File {
                folder: folder.as_deref(),
                path,
                size: *size,
                modified_at: *modified_at,
                hash: *hash,
            },
        }
    }

    pub(crate) fn to_stored_value(&self) -> Result<Option<StoredValue>, DatabaseError> {
        match self {
            Self::Missing => Ok(None),
            Self::Integer(n) => {
                fingerprint_of(Value::Integer(*n)).map(|fp| Some(StoredValue::Fingerprint(fp)))
            }
            Self::Timestamp(t) => {
                fingerprint_of(Value::Timestamp(*t)).map(|fp| Some(StoredValue::Fingerprint(fp)))
            }
            Self::Boolean(b) => {
                fingerprint_of(Value::Boolean(*b)).map(|fp| Some(StoredValue::Fingerprint(fp)))
            }
            Self::Text { fp, .. } | Self::Bytes { fp, .. } | Self::Fingerprint(fp) => {
                Ok(Some(StoredValue::Fingerprint(*fp)))
            }
            Self::Hash(h) => {
                fingerprint_of(Value::Hash(*h)).map(|fp| Some(StoredValue::Fingerprint(fp)))
            }
            Self::File {
                folder, path, hash, ..
            } => Ok(Some(StoredValue::File {
                folder: folder.clone(),
                path: path.clone(),
                hash: *hash,
            })),
        }
    }

    pub(crate) fn to_value(&self) -> Value<'_> {
        match self {
            Self::Missing => Value::Missing,
            Self::Integer(n) => Value::Integer(*n),
            Self::Timestamp(t) => Value::Timestamp(*t),
            Self::Boolean(b) => Value::Boolean(*b),
            Self::Text { text, .. } => Value::Text(text),
            Self::Bytes { bytes, .. } => Value::Bytes(bytes),
            Self::Hash(h) => Value::Hash(*h),
            Self::Fingerprint(fp) => Value::Fingerprint(*fp),
            Self::File {
                folder,
                path,
                size,
                modified_at,
                hash,
            } => Value::File {
                folder: folder.as_deref(),
                path,
                meta: FileMeta {
                    size: *size,
                    modified_at: *modified_at,
                    hash: *hash,
                },
            },
        }
    }
}

pub(crate) fn encode_key_from_row(
    properties: &[Property],
    row: BatchRow<'_>,
    only_key_role: bool,
) -> Result<Vec<u8>, DatabaseError> {
    let mut fingerprints = Vec::new();
    for (index, property) in properties.iter().enumerate() {
        if only_key_role && property.role != PropertyRole::Key {
            continue;
        }
        let prop_id = property_id_from_index(index)?;
        let value = row
            .batch
            .get(row.row, prop_id)
            .ok_or_else(|| DatabaseError::Failed {
                code: 0,
                message: format!("missing key property slot '{}'", property.name),
            })?;
        fingerprints.push(fingerprint_of(value)?);
    }
    encode_key_blob(&fingerprints)
}

pub(crate) fn encode_key_blob(fingerprints: &[Fingerprint]) -> Result<Vec<u8>, DatabaseError> {
    let mut blob = Vec::new();
    for fp in fingerprints {
        let bytes = fp.as_bytes();
        let len = u8::try_from(bytes.len()).map_err(|err| DatabaseError::Failed {
            code: 0,
            message: format!("fingerprint length exceeds u8: {err}"),
        })?;
        blob.push(len);
        blob.extend_from_slice(bytes);
    }
    Ok(blob)
}

pub(crate) fn decode_key_blob(
    blob: &[u8],
    expected_count: usize,
) -> Result<Vec<Fingerprint>, DatabaseError> {
    let mut cursor: usize = 0;
    let mut fingerprints = Vec::with_capacity(expected_count);
    for _ in 0..expected_count {
        let len_byte = *blob
            .get(cursor)
            .ok_or_else(|| damaged("truncated key_blob length byte".to_owned()))?;
        cursor = cursor
            .checked_add(1)
            .ok_or_else(|| damaged("key_blob cursor overflow".to_owned()))?;
        let len = usize::from(len_byte);
        if len > FINGERPRINT_MAX_LEN {
            return Err(damaged(format!(
                "key_blob fingerprint length {len} exceeds {FINGERPRINT_MAX_LEN}"
            )));
        }
        let end = cursor
            .checked_add(len)
            .ok_or_else(|| damaged("key_blob slice overflow".to_owned()))?;
        let slice = blob
            .get(cursor..end)
            .ok_or_else(|| damaged("truncated key_blob fingerprint bytes".to_owned()))?;
        let fp = Fingerprint::from_bytes(slice)
            .ok_or_else(|| damaged("invalid fingerprint bytes in key_blob".to_owned()))?;
        fingerprints.push(fp);
        cursor = end;
    }
    if cursor != blob.len() {
        return Err(damaged(format!(
            "key_blob has {} unexpected trailing bytes",
            blob.len().saturating_sub(cursor)
        )));
    }
    Ok(fingerprints)
}

pub(crate) fn value_to_field<'a>(
    property: &Property,
    value: Value<'a>,
) -> Result<VersionField<'a>, DatabaseError> {
    match (property.property_type, property.keep, value) {
        (_, _, Value::Missing) => Ok(VersionField::Missing),
        (PropertyType::Integer, Keep::Value, Value::Integer(n)) => Ok(VersionField::Integer(n)),
        (PropertyType::Timestamp, Keep::Value, Value::Timestamp(t)) => {
            Ok(VersionField::Timestamp(t))
        }
        (PropertyType::Boolean, Keep::Value, Value::Boolean(b)) => Ok(VersionField::Boolean(b)),
        (PropertyType::Text, Keep::Value, Value::Text(text)) => Ok(VersionField::Text {
            text,
            fp: fingerprint_of(Value::Text(text))?,
        }),
        (PropertyType::Bytes, Keep::Value, Value::Bytes(bytes)) => Ok(VersionField::Bytes {
            bytes,
            fp: fingerprint_of(Value::Bytes(bytes))?,
        }),
        (PropertyType::Text | PropertyType::Bytes, Keep::Hash, Value::Hash(h)) => {
            Ok(VersionField::Hash(h))
        }
        (PropertyType::Text | PropertyType::Bytes, Keep::Fingerprint, Value::Fingerprint(fp)) => {
            Ok(VersionField::Fingerprint(fp))
        }
        (PropertyType::File, Keep::Value, Value::File { folder, path, meta }) => {
            Ok(VersionField::File {
                folder,
                path,
                size: meta.size,
                modified_at: meta.modified_at,
                hash: meta.hash,
            })
        }
        (
            PropertyType::Integer
            | PropertyType::Timestamp
            | PropertyType::Boolean
            | PropertyType::Text
            | PropertyType::Bytes
            | PropertyType::File,
            Keep::Value | Keep::Fingerprint | Keep::Hash,
            Value::Integer(_)
            | Value::Timestamp(_)
            | Value::Boolean(_)
            | Value::Text(_)
            | Value::Bytes(_)
            | Value::Hash(_)
            | Value::Fingerprint(_)
            | Value::File { .. },
        ) => Err(DatabaseError::Failed {
            code: 0,
            message: format!("value type mismatch for property '{}'", property.name),
        }),
    }
}

pub(crate) fn push_field_sql_params(
    property: &Property,
    field: &VersionField<'_>,
    params: &mut Vec<SqlValue>,
) -> Result<(), DatabaseError> {
    match field {
        VersionField::Missing => {
            let nulls = match (property.property_type, property.keep) {
                (
                    PropertyType::Integer | PropertyType::Timestamp | PropertyType::Boolean,
                    Keep::Value,
                )
                | (PropertyType::Text | PropertyType::Bytes, Keep::Hash | Keep::Fingerprint) => 1,
                (PropertyType::Text | PropertyType::Bytes, Keep::Value) => 2,
                (PropertyType::File, Keep::Value) => 5,
                (
                    PropertyType::Integer
                    | PropertyType::Timestamp
                    | PropertyType::Boolean
                    | PropertyType::File,
                    Keep::Hash | Keep::Fingerprint,
                ) => {
                    return Err(damaged(format!(
                        "invalid property storage combination for '{}'",
                        property.name
                    )));
                }
            };
            for _ in 0..nulls {
                params.push(SqlValue::Null);
            }
        }
        VersionField::Integer(n) => params.push(SqlValue::Integer(*n)),
        VersionField::Timestamp(Timestamp(t)) => params.push(SqlValue::Integer(*t)),
        VersionField::Boolean(b) => params.push(SqlValue::Integer(i64::from(*b))),
        VersionField::Text { text, fp } => {
            params.push(SqlValue::Text((*text).to_owned()));
            params.push(SqlValue::Blob(fp.as_bytes().to_vec()));
        }
        VersionField::Bytes { bytes, fp } => {
            params.push(SqlValue::Blob((*bytes).to_vec()));
            params.push(SqlValue::Blob(fp.as_bytes().to_vec()));
        }
        VersionField::Hash(Hash(h)) => params.push(SqlValue::Blob(h.to_vec())),
        VersionField::Fingerprint(fp) => params.push(SqlValue::Blob(fp.as_bytes().to_vec())),
        VersionField::File {
            folder,
            path,
            size,
            modified_at,
            hash,
        } => {
            params.push(match folder {
                Some(name) => SqlValue::Text((*name).to_owned()),
                None => SqlValue::Null,
            });
            params.push(SqlValue::Text((*path).to_owned()));
            params.push(SqlValue::Integer(*size));
            params.push(SqlValue::Integer(modified_at.0));
            params.push(SqlValue::Blob(hash.0.to_vec()));
        }
    }
    Ok(())
}

pub(crate) fn hash_version(
    meta: VersionMeta<'_>,
    fields: Option<&[VersionField<'_>]>,
) -> Result<Hash, DatabaseError> {
    let mut hasher = Hasher::new();
    hasher.update(HASH_VERSION_TAG);
    hasher.update(&meta.version_id.to_le_bytes());
    hasher.update(&meta.fact_id.to_le_bytes());
    hasher.update(&meta.partition_id.to_le_bytes());
    hasher.update(&[u8::from(meta.retracted)]);
    update_len_prefixed(&mut hasher, meta.note.as_bytes())?;
    hasher.update(&meta.recorded_at.to_le_bytes());

    if let Some(version_fields) = fields {
        for field in version_fields {
            match field {
                VersionField::Missing => hasher.update(&[0]),
                VersionField::Integer(n) => {
                    hasher.update(&[1]);
                    hasher.update(&n.to_le_bytes());
                }
                VersionField::Timestamp(Timestamp(t)) => {
                    hasher.update(&[1]);
                    hasher.update(&t.to_le_bytes());
                }
                VersionField::Boolean(b) => {
                    hasher.update(&[1, u8::from(*b)]);
                }
                VersionField::Text { text, fp } => {
                    hasher.update(&[1]);
                    update_len_prefixed(&mut hasher, text.as_bytes())?;
                    update_len_prefixed(&mut hasher, fp.as_bytes())?;
                }
                VersionField::Bytes { bytes, fp } => {
                    hasher.update(&[1]);
                    update_len_prefixed(&mut hasher, bytes)?;
                    update_len_prefixed(&mut hasher, fp.as_bytes())?;
                }
                VersionField::Hash(Hash(h)) => {
                    hasher.update(&[1]);
                    hasher.update(h);
                }
                VersionField::Fingerprint(fp) => {
                    hasher.update(&[1]);
                    update_len_prefixed(&mut hasher, fp.as_bytes())?;
                }
                VersionField::File {
                    folder,
                    path,
                    size,
                    hash,
                    // mtime is intentionally omitted so mtime-only updates do not break integrity.
                    modified_at: _,
                } => {
                    hasher.update(&[1]);
                    match folder {
                        Some(name) => {
                            hasher.update(&[1]);
                            update_len_prefixed(&mut hasher, name.as_bytes())?;
                        }
                        None => hasher.update(&[0]),
                    }
                    update_len_prefixed(&mut hasher, path.as_bytes())?;
                    hasher.update(&size.to_le_bytes());
                    hasher.update(&hash.0);
                }
            }
        }
    }

    Ok(hasher.finish())
}

pub(crate) fn read_owned_field(
    row: &Row<'_>,
    col: &mut usize,
    property: &Property,
) -> Result<OwnedField, DatabaseError> {
    let field = match (property.property_type, property.keep) {
        (PropertyType::Integer, Keep::Value) => match read_ref(row, col)? {
            ValueRef::Null => OwnedField::Missing,
            ValueRef::Integer(n) => OwnedField::Integer(n),
            ValueRef::Real(_) | ValueRef::Text(_) | ValueRef::Blob(_) => {
                return Err(damaged(format!(
                    "expected INTEGER for property '{}'",
                    property.name
                )));
            }
        },
        (PropertyType::Timestamp, Keep::Value) => match read_ref(row, col)? {
            ValueRef::Null => OwnedField::Missing,
            ValueRef::Integer(t) => OwnedField::Timestamp(Timestamp(t)),
            ValueRef::Real(_) | ValueRef::Text(_) | ValueRef::Blob(_) => {
                return Err(damaged(format!(
                    "expected INTEGER timestamp for property '{}'",
                    property.name
                )));
            }
        },
        (PropertyType::Boolean, Keep::Value) => match read_ref(row, col)? {
            ValueRef::Null => OwnedField::Missing,
            ValueRef::Integer(0) => OwnedField::Boolean(false),
            ValueRef::Integer(1) => OwnedField::Boolean(true),
            ValueRef::Integer(_) | ValueRef::Real(_) | ValueRef::Text(_) | ValueRef::Blob(_) => {
                return Err(damaged(format!(
                    "expected boolean INTEGER (0 or 1) for property '{}'",
                    property.name
                )));
            }
        },
        (PropertyType::Text, Keep::Value) => read_text_field(row, col, &property.name)?,
        (PropertyType::Bytes, Keep::Value) => read_bytes_field(row, col, &property.name)?,
        (PropertyType::Text | PropertyType::Bytes, Keep::Hash) => match read_ref(row, col)? {
            ValueRef::Null => OwnedField::Missing,
            ValueRef::Blob(raw) => OwnedField::Hash(parse_hash(raw, &property.name)?),
            ValueRef::Integer(_) | ValueRef::Real(_) | ValueRef::Text(_) => {
                return Err(damaged(format!(
                    "expected BLOB hash for property '{}'",
                    property.name
                )));
            }
        },
        (PropertyType::Text | PropertyType::Bytes, Keep::Fingerprint) => {
            match read_ref(row, col)? {
                ValueRef::Null => OwnedField::Missing,
                ValueRef::Blob(raw) => {
                    OwnedField::Fingerprint(parse_fingerprint(raw, &property.name)?)
                }
                ValueRef::Integer(_) | ValueRef::Real(_) | ValueRef::Text(_) => {
                    return Err(damaged(format!(
                        "expected BLOB fingerprint for property '{}'",
                        property.name
                    )));
                }
            }
        }
        (PropertyType::File, Keep::Value) => read_file_field(row, col, &property.name)?,
        (
            PropertyType::Integer
            | PropertyType::Timestamp
            | PropertyType::Boolean
            | PropertyType::File,
            Keep::Hash | Keep::Fingerprint,
        ) => {
            return Err(damaged(format!(
                "invalid property storage combination for '{}'",
                property.name
            )));
        }
    };

    if matches!(field, OwnedField::Missing) && property.role != PropertyRole::Optional {
        return Err(damaged(format!(
            "required/key property '{}' is NULL in stored version",
            property.name
        )));
    }
    Ok(field)
}

fn read_text_field(
    row: &Row<'_>,
    col: &mut usize,
    prop_name: &str,
) -> Result<OwnedField, DatabaseError> {
    let text_ref = read_ref(row, col)?;
    let fp_ref = read_ref(row, col)?;
    match (text_ref, fp_ref) {
        (ValueRef::Null, ValueRef::Null) => Ok(OwnedField::Missing),
        (ValueRef::Text(bytes), ValueRef::Blob(fp_bytes)) => {
            let text = std::str::from_utf8(bytes)
                .map_err(|err| {
                    damaged(format!(
                        "invalid UTF-8 for text property '{prop_name}': {err}"
                    ))
                })?
                .to_owned();
            let fp = parse_fingerprint(fp_bytes, prop_name)?;
            let expected = fingerprint_of(Value::Text(&text))?;
            if fp != expected {
                return Err(damaged(format!(
                    "fingerprint mismatch for text property '{prop_name}'"
                )));
            }
            Ok(OwnedField::Text { text, fp })
        }
        (
            ValueRef::Null
            | ValueRef::Integer(_)
            | ValueRef::Real(_)
            | ValueRef::Text(_)
            | ValueRef::Blob(_),
            ValueRef::Null
            | ValueRef::Integer(_)
            | ValueRef::Real(_)
            | ValueRef::Text(_)
            | ValueRef::Blob(_),
        ) => Err(damaged(format!(
            "corrupt text/fingerprint columns for property '{prop_name}'"
        ))),
    }
}

fn read_bytes_field(
    row: &Row<'_>,
    col: &mut usize,
    prop_name: &str,
) -> Result<OwnedField, DatabaseError> {
    let bytes_ref = read_ref(row, col)?;
    let fp_ref = read_ref(row, col)?;
    match (bytes_ref, fp_ref) {
        (ValueRef::Null, ValueRef::Null) => Ok(OwnedField::Missing),
        (ValueRef::Blob(raw), ValueRef::Blob(fp_bytes)) => {
            let bytes = raw.to_vec();
            let fp = parse_fingerprint(fp_bytes, prop_name)?;
            let expected = fingerprint_of(Value::Bytes(&bytes))?;
            if fp != expected {
                return Err(damaged(format!(
                    "fingerprint mismatch for bytes property '{prop_name}'"
                )));
            }
            Ok(OwnedField::Bytes { bytes, fp })
        }
        (
            ValueRef::Null
            | ValueRef::Integer(_)
            | ValueRef::Real(_)
            | ValueRef::Text(_)
            | ValueRef::Blob(_),
            ValueRef::Null
            | ValueRef::Integer(_)
            | ValueRef::Real(_)
            | ValueRef::Text(_)
            | ValueRef::Blob(_),
        ) => Err(damaged(format!(
            "corrupt bytes/fingerprint columns for property '{prop_name}'"
        ))),
    }
}

fn read_file_field(
    row: &Row<'_>,
    col: &mut usize,
    prop_name: &str,
) -> Result<OwnedField, DatabaseError> {
    let folder_ref = read_ref(row, col)?;
    let path_ref = read_ref(row, col)?;
    let size_ref = read_ref(row, col)?;
    let mtime_ref = read_ref(row, col)?;
    let hash_ref = read_ref(row, col)?;

    if matches!(
        (folder_ref, path_ref, size_ref, mtime_ref, hash_ref),
        (
            ValueRef::Null,
            ValueRef::Null,
            ValueRef::Null,
            ValueRef::Null,
            ValueRef::Null
        )
    ) {
        return Ok(OwnedField::Missing);
    }

    let folder = match folder_ref {
        ValueRef::Null => None,
        ValueRef::Text(bytes) => Some(
            std::str::from_utf8(bytes)
                .map_err(|err| {
                    damaged(format!(
                        "invalid UTF-8 folder for property '{prop_name}': {err}"
                    ))
                })?
                .to_owned(),
        ),
        ValueRef::Integer(_) | ValueRef::Real(_) | ValueRef::Blob(_) => {
            return Err(damaged(format!(
                "expected TEXT or NULL folder for file property '{prop_name}'"
            )));
        }
    };
    let path = match path_ref {
        ValueRef::Text(bytes) => std::str::from_utf8(bytes)
            .map_err(|err| {
                damaged(format!(
                    "invalid UTF-8 path for property '{prop_name}': {err}"
                ))
            })?
            .to_owned(),
        ValueRef::Null | ValueRef::Integer(_) | ValueRef::Real(_) | ValueRef::Blob(_) => {
            return Err(damaged(format!(
                "expected TEXT path for file property '{prop_name}'"
            )));
        }
    };
    let size = match size_ref {
        ValueRef::Integer(n) => n,
        ValueRef::Null | ValueRef::Real(_) | ValueRef::Text(_) | ValueRef::Blob(_) => {
            return Err(damaged(format!(
                "expected INTEGER size for file property '{prop_name}'"
            )));
        }
    };
    let modified_at = match mtime_ref {
        ValueRef::Integer(t) => Timestamp(t),
        ValueRef::Null | ValueRef::Real(_) | ValueRef::Text(_) | ValueRef::Blob(_) => {
            return Err(damaged(format!(
                "expected INTEGER mtime for file property '{prop_name}'"
            )));
        }
    };
    let hash = match hash_ref {
        ValueRef::Blob(raw) => parse_hash(raw, prop_name)?,
        ValueRef::Null | ValueRef::Integer(_) | ValueRef::Real(_) | ValueRef::Text(_) => {
            return Err(damaged(format!(
                "expected BLOB hash for file property '{prop_name}'"
            )));
        }
    };

    Ok(OwnedField::File {
        folder,
        path,
        size,
        modified_at,
        hash,
    })
}

pub(crate) fn read_i64(row: &Row<'_>, col: &mut usize, name: &str) -> Result<i64, DatabaseError> {
    match read_ref(row, col)? {
        ValueRef::Integer(n) => Ok(n),
        ValueRef::Null | ValueRef::Real(_) | ValueRef::Text(_) | ValueRef::Blob(_) => {
            Err(damaged(format!("expected INTEGER column '{name}'")))
        }
    }
}

pub(crate) fn read_opt_i64(
    row: &Row<'_>,
    col: &mut usize,
    name: &str,
) -> Result<Option<i64>, DatabaseError> {
    match read_ref(row, col)? {
        ValueRef::Null => Ok(None),
        ValueRef::Integer(n) => Ok(Some(n)),
        ValueRef::Real(_) | ValueRef::Text(_) | ValueRef::Blob(_) => {
            Err(damaged(format!("expected INTEGER or NULL column '{name}'")))
        }
    }
}

pub(crate) fn read_text(
    row: &Row<'_>,
    col: &mut usize,
    name: &str,
) -> Result<String, DatabaseError> {
    match read_ref(row, col)? {
        ValueRef::Text(bytes) => std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|err| damaged(format!("invalid UTF-8 in column '{name}': {err}"))),
        ValueRef::Null | ValueRef::Integer(_) | ValueRef::Real(_) | ValueRef::Blob(_) => {
            Err(damaged(format!("expected TEXT column '{name}'")))
        }
    }
}

pub(crate) fn read_blob(
    row: &Row<'_>,
    col: &mut usize,
    name: &str,
) -> Result<Vec<u8>, DatabaseError> {
    match read_ref(row, col)? {
        ValueRef::Blob(bytes) => Ok(bytes.to_vec()),
        ValueRef::Null | ValueRef::Integer(_) | ValueRef::Real(_) | ValueRef::Text(_) => {
            Err(damaged(format!("expected BLOB column '{name}'")))
        }
    }
}

pub(crate) fn read_hash(row: &Row<'_>, col: &mut usize, name: &str) -> Result<Hash, DatabaseError> {
    match read_ref(row, col)? {
        ValueRef::Blob(bytes) => parse_hash(bytes, name),
        ValueRef::Null | ValueRef::Integer(_) | ValueRef::Real(_) | ValueRef::Text(_) => {
            Err(damaged(format!("expected BLOB hash column '{name}'")))
        }
    }
}

fn read_ref<'a>(row: &'a Row<'_>, col: &mut usize) -> Result<ValueRef<'a>, DatabaseError> {
    let index = *col;
    *col = index
        .checked_add(1)
        .ok_or_else(|| damaged("column index overflow".to_owned()))?;
    row.get_ref(index)
        .map_err(|err| damaged(format!("failed to read column {index}: {err}")))
}

pub(crate) fn parse_hash(bytes: &[u8], name: &str) -> Result<Hash, DatabaseError> {
    let array: [u8; HASH_LEN] = bytes.try_into().map_err(|err| {
        damaged(format!(
            "hash for '{name}' has length {}, expected {HASH_LEN}: {err}",
            bytes.len()
        ))
    })?;
    Ok(Hash(array))
}

fn parse_fingerprint(bytes: &[u8], name: &str) -> Result<Fingerprint, DatabaseError> {
    Fingerprint::from_bytes(bytes).ok_or_else(|| {
        damaged(format!(
            "fingerprint for '{name}' has invalid length {}",
            bytes.len()
        ))
    })
}

pub(crate) fn extract_key_fingerprints(
    kind: &Kind,
    fields: &[OwnedField],
) -> Result<Vec<Fingerprint>, DatabaseError> {
    let mut key = Vec::new();
    for (property, field) in kind.properties.iter().zip(fields.iter()) {
        if property.role != PropertyRole::Key {
            continue;
        }
        let fp = match field {
            OwnedField::Integer(n) => fingerprint_of(Value::Integer(*n))?,
            OwnedField::Timestamp(t) => fingerprint_of(Value::Timestamp(*t))?,
            OwnedField::Boolean(b) => fingerprint_of(Value::Boolean(*b))?,
            OwnedField::Text { fp, .. }
            | OwnedField::Bytes { fp, .. }
            | OwnedField::Fingerprint(fp) => *fp,
            OwnedField::Hash(h) => fingerprint_of(Value::Hash(*h))?,
            OwnedField::Missing | OwnedField::File { .. } => {
                return Err(damaged(format!(
                    "key property '{}' holds non-key value",
                    property.name
                )));
            }
        };
        key.push(fp);
    }
    Ok(key)
}

pub(crate) fn compile_filter(
    kind: &Kind,
    filter: &Filter,
    sql: &mut String,
    params: &mut Vec<SqlValue>,
) -> Result<(), DatabaseError> {
    match filter {
        Filter::Equals(prop_id, target) => {
            compile_equals(kind, *prop_id, target.as_ref(), sql, params)
        }
        Filter::And(left, right) => {
            sql.push('(');
            compile_filter(kind, left, sql, params)?;
            sql.push_str(" AND ");
            compile_filter(kind, right, sql, params)?;
            sql.push(')');
            Ok(())
        }
        Filter::Or(left, right) => {
            sql.push('(');
            compile_filter(kind, left, sql, params)?;
            sql.push_str(" OR ");
            compile_filter(kind, right, sql, params)?;
            sql.push(')');
            Ok(())
        }
    }
}

fn compile_equals(
    kind: &Kind,
    prop_id: PropertyId,
    target: Option<&Fingerprint>,
    sql: &mut String,
    params: &mut Vec<SqlValue>,
) -> Result<(), DatabaseError> {
    let prop_index = usize::try_from(prop_id.0).map_err(|err| DatabaseError::Failed {
        code: 0,
        message: format!("invalid property id {}: {err}", prop_id.0),
    })?;
    let property = kind
        .properties
        .get(prop_index)
        .ok_or_else(|| DatabaseError::Failed {
            code: 0,
            message: format!("unknown property id {} on kind '{}'", prop_id.0, kind.name),
        })?;

    let Some(fp) = target else {
        let res = if property.property_type == PropertyType::File {
            write!(sql, "v.p{prop_index}_path IS NULL")
        } else {
            write!(sql, "v.p{prop_index} IS NULL")
        };
        return res.map_err(fmt_error);
    };

    match (property.property_type, property.keep) {
        (PropertyType::Integer | PropertyType::Timestamp, Keep::Value) => {
            let Ok(bytes) = <[u8; 8]>::try_from(fp.as_bytes()) else {
                sql.push_str("1 = 0");
                return Ok(());
            };
            let idx = push_param(params, SqlValue::Integer(i64::from_le_bytes(bytes)));
            write!(sql, "v.p{prop_index} = ?{idx}").map_err(fmt_error)
        }
        (PropertyType::Boolean, Keep::Value) => {
            let value = match fp.as_bytes() {
                [0] => 0_i64,
                [1] => 1_i64,
                _ => {
                    sql.push_str("1 = 0");
                    return Ok(());
                }
            };
            let idx = push_param(params, SqlValue::Integer(value));
            write!(sql, "v.p{prop_index} = ?{idx}").map_err(fmt_error)
        }
        (PropertyType::Text | PropertyType::Bytes, Keep::Value) => {
            let idx = push_param(params, SqlValue::Blob(fp.as_bytes().to_vec()));
            write!(sql, "v.p{prop_index}_fp = ?{idx}").map_err(fmt_error)
        }
        (PropertyType::Text | PropertyType::Bytes, Keep::Hash | Keep::Fingerprint) => {
            let idx = push_param(params, SqlValue::Blob(fp.as_bytes().to_vec()));
            write!(sql, "v.p{prop_index} = ?{idx}").map_err(fmt_error)
        }
        (PropertyType::File, Keep::Value) => {
            let idx = push_param(params, SqlValue::Blob(fp.as_bytes().to_vec()));
            write!(sql, "v.p{prop_index}_hash = ?{idx}").map_err(fmt_error)
        }
        (
            PropertyType::Integer
            | PropertyType::Timestamp
            | PropertyType::Boolean
            | PropertyType::File,
            Keep::Hash | Keep::Fingerprint,
        ) => Err(damaged(format!(
            "invalid property storage combination for '{}'",
            property.name
        ))),
    }
}

fn push_param(params: &mut Vec<SqlValue>, value: SqlValue) -> usize {
    params.push(value);
    params.len()
}

fn update_len_prefixed(hasher: &mut Hasher, bytes: &[u8]) -> Result<(), DatabaseError> {
    let len = u64::try_from(bytes.len())
        .map_err(|err| damaged(format!("value length exceeds u64: {err}")))?;
    hasher.update(&len.to_le_bytes());
    hasher.update(bytes);
    Ok(())
}

pub(crate) fn property_id_from_index(index: usize) -> Result<PropertyId, DatabaseError> {
    u32::try_from(index)
        .map(PropertyId)
        .map_err(|err| DatabaseError::Failed {
            code: 0,
            message: format!("property index exceeds u32 ({index}): {err}"),
        })
}

fn fingerprint_of(value: Value<'_>) -> Result<Fingerprint, DatabaseError> {
    Fingerprint::of(value).ok_or_else(|| DatabaseError::Failed {
        code: 0,
        message: "expected non-missing value for fingerprint".to_owned(),
    })
}

fn fmt_error(err: std::fmt::Error) -> DatabaseError {
    DatabaseError::Failed {
        code: 0,
        message: format!("failed to format SQL query: {err}"),
    }
}

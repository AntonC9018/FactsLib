//! How property values, keys and integrity hashes are stored.

use facts_core::{
    AttemptId, BatchRow, ChangeSetId, DatabaseError, FileMeta, FileOrigin, FileWriterId,
    Fingerprint, Hash, Hasher, Keep, Kind, MadeBy, Property, PropertyId, PropertyRole,
    PropertyType, RelativePath, StoredFile, StoredValue, Timestamp, Value, properties_with_ids,
};
use rusqlite::types::Value as SqlValue;

use crate::columns::Columns;
use crate::error::{damaged, internal};
use crate::schema_sql::{invalid_property_storage, property_columns};

const INTEGRITY_TAG: &[u8] = b"facts-version-v1\0";
/// Comes before what the jobs output when the version was entered by hand.
const JOBS_VERSION_TAG: &[u8] = b"jobs-version\0";
/// Comes before the job of a version, so that a version without one has another hash.
const MADE_BY_TAG: &[u8] = b"made-by\0";

/// A property value with its fingerprint, so that long text is hashed once.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Field<'a> {
    pub(crate) value: Value<'a>,
    /// `None` if the value is missing.
    pub(crate) fingerprint: Option<Fingerprint>,
}

impl<'a> Field<'a> {
    pub(crate) const MISSING: Self = Self {
        value: Value::Missing,
        fingerprint: None,
    };

    fn new(value: Value<'a>) -> Self {
        Self {
            value,
            fingerprint: Fingerprint::of(value),
        }
    }

    pub(crate) fn to_stored_value(self) -> Option<StoredValue> {
        if let Value::File { origin, path, meta } = self.value {
            return Some(StoredValue::File(StoredFile::new(origin, path, meta)));
        }
        self.fingerprint.map(StoredValue::Fingerprint)
    }
}

fn value_in_row<'a>(
    row: BatchRow<'a>,
    id: PropertyId,
    property: &Property,
) -> Result<Value<'a>, DatabaseError> {
    row.batch
        .get(row.row, id)
        .ok_or_else(|| internal(format!("row has no property '{}'", property.name)))
}

/// Returns a field for each property of `kind`.
pub(crate) fn fields_of_row<'a>(
    kind: &Kind,
    row: BatchRow<'a>,
) -> Result<Vec<Field<'a>>, DatabaseError> {
    properties_with_ids(&kind.properties)
        .map(|(id, property)| Ok(Field::new(value_in_row(row, id, property)?)))
        .collect()
}

pub(crate) fn key_of_fields(
    kind: &Kind,
    fields: &[Field<'_>],
) -> Result<Vec<Fingerprint>, DatabaseError> {
    kind.properties
        .iter()
        .zip(fields)
        .filter(|(property, _)| property.role == PropertyRole::Key)
        .map(|(property, field)| {
            field
                .fingerprint
                .ok_or_else(|| internal(format!("key property '{}' is missing", property.name)))
        })
        .collect()
}

/// Appends a parameter for each column of a key into `params`.
pub(crate) fn push_key_params(
    properties: &[&Property],
    key: &[Fingerprint],
    params: &mut Vec<SqlValue>,
) -> Result<(), DatabaseError> {
    if key.len() != properties.len() {
        return Err(internal(format!(
            "key has {} values instead of {}",
            key.len(),
            properties.len()
        )));
    }
    for (property, &fingerprint) in properties.iter().zip(key) {
        params.push(compared_param(property, fingerprint)?);
    }
    Ok(())
}

/// Returns a parameter for each column of a key.
pub(crate) fn key_params<'a>(
    key_properties: impl Iterator<Item = (PropertyId, &'a Property)>,
    key: &[Fingerprint],
) -> Result<Vec<SqlValue>, DatabaseError> {
    let properties: Vec<_> = key_properties.map(|(_, property)| property).collect();
    let mut params = Vec::with_capacity(properties.len());
    push_key_params(&properties, key, &mut params)?;
    Ok(params)
}

/// Returns the parameter to compare with, or store in, the [`compared_column`] of `property`.
///
/// [`compared_column`]: crate::schema_sql::compared_column
pub(crate) fn compared_param(
    property: &Property,
    fingerprint: Fingerprint,
) -> Result<SqlValue, DatabaseError> {
    let bytes = fingerprint.as_bytes();
    match (property.property_type, property.keep) {
        (PropertyType::Integer | PropertyType::Timestamp, _) => bytes
            .try_into()
            .map(|bytes| SqlValue::Integer(i64::from_le_bytes(bytes)))
            .map_err(internal),
        (PropertyType::Boolean, _) => match bytes {
            [value @ (0 | 1)] => Ok(SqlValue::Integer(i64::from(*value))),
            _ => Err(internal(format!(
                "the fingerprint of '{}' is not that of a boolean",
                property.name
            ))),
        },
        (PropertyType::File, _) | (PropertyType::Text | PropertyType::Bytes, Keep::Hash) => {
            if bytes.len() != size_of::<Hash>() {
                return Err(internal(format!(
                    "the hash of '{}' has {} bytes instead of {}",
                    property.name,
                    bytes.len(),
                    size_of::<Hash>()
                )));
            }
            Ok(SqlValue::Blob(bytes.to_vec()))
        }
        (PropertyType::Text | PropertyType::Bytes, Keep::Value | Keep::Fingerprint) => {
            Ok(SqlValue::Blob(bytes.to_vec()))
        }
    }
}

/// Reads the columns of the key of a fact.
pub(crate) fn read_key(
    columns: &mut Columns<'_>,
    kind: &Kind,
) -> Result<Vec<Fingerprint>, DatabaseError> {
    kind.key_properties()
        .map(|(_, property)| {
            read_compared(columns, property)?
                .ok_or_else(|| damaged(format!("key property '{}' is NULL", property.name)))
        })
        .collect()
}

/// Reads the [`compared_column`] of `property`.
///
/// [`compared_column`]: crate::schema_sql::compared_column
pub(crate) fn read_compared(
    columns: &mut Columns<'_>,
    property: &Property,
) -> Result<Option<Fingerprint>, DatabaseError> {
    let name = &property.name;
    match (property.property_type, property.keep) {
        (PropertyType::Integer | PropertyType::Timestamp | PropertyType::Boolean, _) => {
            Ok(read_field(columns, property)?.fingerprint)
        }
        (PropertyType::Text | PropertyType::Bytes, Keep::Hash) | (PropertyType::File, _) => {
            Ok(columns
                .optional_hash(name)?
                .and_then(|hash| Fingerprint::of(Value::Hash(hash))))
        }
        (PropertyType::Text | PropertyType::Bytes, Keep::Value | Keep::Fingerprint) => {
            read_fingerprint(columns, name)
        }
    }
}

fn read_fingerprint(
    columns: &mut Columns<'_>,
    name: &str,
) -> Result<Option<Fingerprint>, DatabaseError> {
    let Some(bytes) = columns.optional_blob(name)? else {
        return Ok(None);
    };
    match Fingerprint::from_bytes(bytes) {
        Some(fingerprint) => Ok(Some(fingerprint)),
        None => Err(damaged(format!(
            "fingerprint of property '{name}' has {} bytes",
            bytes.len()
        ))),
    }
}

/// Appends a parameter for each column that stores `property`.
pub(crate) fn push_field_params(
    id: PropertyId,
    property: &Property,
    field: Field<'_>,
    params: &mut Vec<SqlValue>,
) -> Result<(), DatabaseError> {
    match (property.property_type, property.keep, field.value) {
        (_, _, Value::Missing) => {
            params.extend(property_columns(id, property)?.map(|_| SqlValue::Null));
        }
        (PropertyType::Integer, Keep::Value, Value::Integer(number))
        | (PropertyType::Timestamp, Keep::Value, Value::Timestamp(Timestamp(number))) => {
            params.push(SqlValue::Integer(number));
        }
        (PropertyType::Boolean, Keep::Value, Value::Boolean(value)) => {
            params.push(SqlValue::Integer(i64::from(value)));
        }
        (PropertyType::Text, Keep::Value, Value::Text(text)) => {
            params.push(SqlValue::Text(text.to_owned()));
            params.push(fingerprint_param(field)?);
        }
        (PropertyType::Bytes, Keep::Value, Value::Bytes(bytes)) => {
            params.push(SqlValue::Blob(bytes.to_vec()));
            params.push(fingerprint_param(field)?);
        }
        (PropertyType::Text | PropertyType::Bytes, Keep::Hash, Value::Hash(_))
        | (PropertyType::Text | PropertyType::Bytes, Keep::Fingerprint, Value::Fingerprint(_)) => {
            params.push(fingerprint_param(field)?);
        }
        (PropertyType::File, Keep::Value, Value::File { origin, path, meta }) => {
            params.extend(origin_params(origin));
            params.push(SqlValue::Text(path.to_string()));
            params.push(SqlValue::Integer(meta.size));
            params.push(SqlValue::Integer(meta.modified_at.0));
            params.push(SqlValue::Integer(i64::from(meta.hash_again)));
            params.push(SqlValue::Blob(meta.hash.0.to_vec()));
        }
        _ => {
            return Err(internal(format!(
                "property '{}' was given a value of another type",
                property.name
            )));
        }
    }
    Ok(())
}

/// Returns the parameters for the folder, the attempt, the change set and the index of a file.
pub(crate) fn origin_params(origin: FileOrigin<'_>) -> [SqlValue; 4] {
    match origin {
        FileOrigin::InputFolder(name) => [
            SqlValue::Text(name.to_owned()),
            SqlValue::Null,
            SqlValue::Null,
            SqlValue::Null,
        ],
        FileOrigin::Written { by, index } => {
            let [attempt, change_set] = match by {
                FileWriterId::Attempt(attempt) => [SqlValue::Integer(attempt.0), SqlValue::Null],
                FileWriterId::ChangeSet(change_set) => {
                    [SqlValue::Null, SqlValue::Integer(change_set.0)]
                }
            };
            [
                SqlValue::Null,
                attempt,
                change_set,
                SqlValue::Integer(i64::from(index)),
            ]
        }
    }
}

fn fingerprint_param(field: Field<'_>) -> Result<SqlValue, DatabaseError> {
    let fingerprint = field
        .fingerprint
        .ok_or_else(|| internal("a value has no fingerprint"))?;
    Ok(SqlValue::Blob(fingerprint.as_bytes().to_vec()))
}

/// Reads the columns that store `property`.
pub(crate) fn read_field<'a>(
    columns: &mut Columns<'a>,
    property: &Property,
) -> Result<Field<'a>, DatabaseError> {
    let name = &property.name;
    let value = match (property.property_type, property.keep) {
        (PropertyType::Integer, Keep::Value) => columns.optional_integer(name)?.map(Value::Integer),
        (PropertyType::Timestamp, Keep::Value) => columns
            .optional_integer(name)?
            .map(|ticks| Value::Timestamp(Timestamp(ticks))),
        (PropertyType::Boolean, Keep::Value) => match columns.optional_integer(name)? {
            None => None,
            Some(0) => Some(Value::Boolean(false)),
            Some(1) => Some(Value::Boolean(true)),
            Some(other) => {
                return Err(damaged(format!(
                    "boolean property '{name}' holds the number {other}"
                )));
            }
        },
        (PropertyType::Text, Keep::Value) => columns.optional_text(name)?.map(Value::Text),
        (PropertyType::Bytes, Keep::Value) => columns.optional_blob(name)?.map(Value::Bytes),
        (PropertyType::Text | PropertyType::Bytes, Keep::Hash) => {
            columns.optional_hash(name)?.map(Value::Hash)
        }
        (PropertyType::Text | PropertyType::Bytes, Keep::Fingerprint) => {
            read_fingerprint(columns, name)?.map(Value::Fingerprint)
        }
        (PropertyType::File, Keep::Value) => read_file(columns, name)?,
        (
            PropertyType::Integer
            | PropertyType::Timestamp
            | PropertyType::Boolean
            | PropertyType::File,
            Keep::Hash | Keep::Fingerprint,
        ) => return Err(invalid_property_storage(property)),
    };
    let field = Field::new(value.unwrap_or(Value::Missing));

    let stores_fingerprint = property.keep == Keep::Value
        && matches!(
            property.property_type,
            PropertyType::Text | PropertyType::Bytes
        );
    if stores_fingerprint
        && columns.optional_blob(name)? != field.fingerprint.as_ref().map(Fingerprint::as_bytes)
    {
        return Err(damaged(format!(
            "the value and the fingerprint of property '{name}' do not match"
        )));
    }
    Ok(field)
}

fn read_file<'a>(
    columns: &mut Columns<'a>,
    name: &str,
) -> Result<Option<Value<'a>>, DatabaseError> {
    let origin = read_origin(columns, name)?;
    let path = columns.optional_text(name)?;
    let size = columns.optional_integer(name)?;
    let modified_at = columns.optional_integer(name)?;
    let hash_again = match columns.optional_integer(name)? {
        None => None,
        Some(0) => Some(false),
        Some(1) => Some(true),
        Some(other) => {
            return Err(damaged(format!(
                "file property '{name}' has the mark {other}"
            )));
        }
    };
    let hash = columns.optional_hash(name)?;
    match (origin, path, size, modified_at, hash_again, hash) {
        (None, None, None, None, None, None) => Ok(None),
        (Some(origin), Some(path), Some(size), Some(modified_at), Some(hash_again), Some(hash)) => {
            if size < 0 {
                return Err(damaged(format!(
                    "file property '{name}' has negative size {size}"
                )));
            }
            let path = RelativePath::new(path)
                .map_err(|error| damaged(format!("file property '{name}': {error}")))?;
            Ok(Some(Value::File {
                origin,
                path,
                meta: FileMeta {
                    size,
                    modified_at: Timestamp(modified_at),
                    hash,
                    hash_again,
                },
            }))
        }
        _ => Err(damaged(format!(
            "some columns of file property '{name}' are NULL"
        ))),
    }
}

/// Reads where a file is, or `None` if there is no file.
fn read_origin<'a>(
    columns: &mut Columns<'a>,
    name: &str,
) -> Result<Option<FileOrigin<'a>>, DatabaseError> {
    let folder = columns.optional_text(name)?;
    let attempt = columns.optional_integer(name)?;
    let change_set = columns.optional_integer(name)?;
    let index = columns
        .optional_integer(name)?
        .map(u32::try_from)
        .transpose()
        .map_err(|err| damaged(format!("file property '{name}' has a wrong index: {err}")))?;
    let by = match (folder, attempt, change_set, index) {
        (None, None, None, None) => return Ok(None),
        (Some(folder), None, None, None) => return Ok(Some(FileOrigin::InputFolder(folder))),
        (None, Some(attempt), None, Some(_)) => FileWriterId::Attempt(AttemptId(attempt)),
        (None, None, Some(change_set), Some(_)) => FileWriterId::ChangeSet(ChangeSetId(change_set)),
        _ => {
            return Err(damaged(format!(
                "file property '{name}' does not say where the file is"
            )));
        }
    };
    Ok(index.map(|index| FileOrigin::Written { by, index }))
}

/// The columns that every version has.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VersionMeta<'a> {
    pub(crate) version_id: i64,
    pub(crate) fact_id: i64,
    pub(crate) partition_id: i64,
    pub(crate) retracted: bool,
    pub(crate) note: &'a str,
    pub(crate) recorded_at: i64,
    pub(crate) made_by: Option<MadeBy>,
    pub(crate) joined: i64,
    pub(crate) jobs_version: Option<i64>,
}

/// Hashes what a version's row holds, except whether it is current, which can change. So a damaged row
/// is noticed when it is read.
///
/// `key` has the fingerprints of the key properties and `fields` has all properties, both in the
/// declared order. A value is labelled with its position, and missing ones are left out. So adding
/// a property at the end changes no hash.
pub(crate) fn hash_version(
    meta: VersionMeta<'_>,
    key: &[Fingerprint],
    fields: &[Field<'_>],
) -> Result<Hash, DatabaseError> {
    let mut hasher = Hasher::new();
    hasher.update(INTEGRITY_TAG);
    hasher.update(&meta.version_id.to_le_bytes());
    hasher.update(&meta.fact_id.to_le_bytes());
    hasher.update(&meta.partition_id.to_le_bytes());
    hasher.update(&[u8::from(meta.retracted)]);
    hash_with_length(&mut hasher, meta.note.as_bytes())?;
    hasher.update(&meta.recorded_at.to_le_bytes());
    hasher.update(&meta.joined.to_le_bytes());
    if let Some(version) = meta.jobs_version {
        hasher.update(JOBS_VERSION_TAG);
        hasher.update(&version.to_le_bytes());
    }
    if let Some(MadeBy { job, attempt }) = meta.made_by {
        hasher.update(MADE_BY_TAG);
        hasher.update(&attempt.0.to_le_bytes());
        hasher.update(&job.rule.0.to_le_bytes());
        hasher.update(&job.anchor.0.to_le_bytes());
    }
    if meta.retracted {
        for fingerprint in key {
            hash_with_length(&mut hasher, fingerprint.as_bytes())?;
        }
    }
    for (position, field) in (0..=u32::MAX).zip(fields) {
        if let Some(fingerprint) = field.fingerprint {
            hasher.update(&position.to_le_bytes());
            hash_value(&mut hasher, field.value, fingerprint)?;
        }
    }
    Ok(hasher.finish())
}

fn hash_value(
    hasher: &mut Hasher,
    value: Value<'_>,
    fingerprint: Fingerprint,
) -> Result<(), DatabaseError> {
    match value {
        Value::Missing | Value::Integer(_) | Value::Timestamp(_) | Value::Boolean(_) => {
            hasher.update(fingerprint.as_bytes());
        }
        Value::Hash(hash) => hasher.update(&hash.0),
        Value::Text(text) => {
            hash_with_length(hasher, text.as_bytes())?;
            hash_with_length(hasher, fingerprint.as_bytes())?;
        }
        Value::Bytes(bytes) => {
            hash_with_length(hasher, bytes)?;
            hash_with_length(hasher, fingerprint.as_bytes())?;
        }
        Value::Fingerprint(_) => hash_with_length(hasher, fingerprint.as_bytes())?,
        // The modification time and the mark to hash again are left out, because they change in place.
        Value::File { origin, path, meta } => {
            match origin {
                FileOrigin::InputFolder(name) => {
                    hasher.update(&[1]);
                    hash_with_length(hasher, name.as_bytes())?;
                }
                FileOrigin::Written { by, index } => {
                    let (tag, id) = match by {
                        FileWriterId::Attempt(attempt) => (2, attempt.0),
                        FileWriterId::ChangeSet(change_set) => (3, change_set.0),
                    };
                    hasher.update(&[tag]);
                    hasher.update(&id.to_le_bytes());
                    hasher.update(&index.to_le_bytes());
                }
            }
            hash_with_length(hasher, path.as_str().as_bytes())?;
            hasher.update(&meta.size.to_le_bytes());
            hasher.update(&meta.hash.0);
        }
    }
    Ok(())
}

fn hash_with_length(hasher: &mut Hasher, bytes: &[u8]) -> Result<(), DatabaseError> {
    let length = u64::try_from(bytes.len()).map_err(internal)?;
    hasher.update(&length.to_le_bytes());
    hasher.update(bytes);
    Ok(())
}

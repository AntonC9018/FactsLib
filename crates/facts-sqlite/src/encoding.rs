//! How property values, keys and integrity hashes are stored.

use facts_core::{
    BatchRow, DatabaseError, FileMeta, Fingerprint, Hash, Hasher, Keep, Kind, Property, PropertyId,
    PropertyRole, PropertyType, StoredValue, Timestamp, Value, properties_with_ids,
};
use rusqlite::types::Value as SqlValue;

use crate::columns::Columns;
use crate::error::{damaged, internal};
use crate::schema_sql::{invalid_property_storage, property_columns};

const INTEGRITY_TAG: &[u8] = b"facts-version-v1\0";

/// A property value with its fingerprint, so that long text is hashed once.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Field<'a> {
    pub(crate) value: Value<'a>,
    /// `None` if the value is missing.
    fingerprint: Option<Fingerprint>,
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
        if let Value::File { folder, path, meta } = self.value {
            return Some(StoredValue::File {
                folder: folder.map(str::to_owned),
                path: path.to_owned(),
                hash: meta.hash,
            });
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
            let name = &property.name;
            let fingerprint = match (property.property_type, property.keep) {
                (PropertyType::Integer | PropertyType::Timestamp | PropertyType::Boolean, _) => {
                    read_field(columns, property)?.fingerprint
                }
                (PropertyType::Text | PropertyType::Bytes, Keep::Hash) => columns
                    .optional_hash(name)?
                    .and_then(|hash| Fingerprint::of(Value::Hash(hash))),
                (PropertyType::Text | PropertyType::Bytes, Keep::Value | Keep::Fingerprint)
                | (PropertyType::File, _) => read_fingerprint(columns, name)?,
            };
            fingerprint.ok_or_else(|| damaged(format!("key property '{name}' is NULL")))
        })
        .collect()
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

/// Pairs each property with its position, and sorts them by name.
fn sorted_by_name<'a>(
    properties: impl Iterator<Item = &'a Property>,
) -> Vec<(usize, &'a Property)> {
    let mut sorted: Vec<_> = properties.enumerate().collect();
    sorted.sort_unstable_by_key(|&(_, property)| &property.name);
    sorted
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
        (PropertyType::File, Keep::Value, Value::File { folder, path, meta }) => {
            params.push(folder.map_or(SqlValue::Null, |name| SqlValue::Text(name.to_owned())));
            params.push(SqlValue::Text(path.to_owned()));
            params.push(SqlValue::Integer(meta.size));
            params.push(SqlValue::Integer(meta.modified_at.0));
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
    let folder = columns.optional_text(name)?;
    let path = columns.optional_text(name)?;
    let size = columns.optional_integer(name)?;
    let modified_at = columns.optional_integer(name)?;
    let hash = columns.optional_hash(name)?;
    match (folder, path, size, modified_at, hash) {
        (None, None, None, None, None) => Ok(None),
        (folder, Some(path), Some(size), Some(modified_at), Some(hash)) => {
            if size < 0 {
                return Err(damaged(format!(
                    "file property '{name}' has negative size {size}"
                )));
            }
            Ok(Some(Value::File {
                folder,
                path,
                meta: FileMeta {
                    size,
                    modified_at: Timestamp(modified_at),
                    hash,
                },
            }))
        }
        _ => Err(damaged(format!(
            "some columns of file property '{name}' are NULL"
        ))),
    }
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
}

/// Hashes the versions of one kind. The values are ordered by property name and missing ones are
/// left out. So the hashes stay valid if the declared order changes or a property is added.
pub(crate) struct VersionHasher<'a> {
    kind_name: &'a str,
    properties: Vec<(usize, &'a Property)>,
    key_properties: Vec<(usize, &'a Property)>,
}

impl<'a> VersionHasher<'a> {
    pub(crate) fn new(kind: &'a Kind) -> Self {
        Self {
            kind_name: &kind.name,
            properties: sorted_by_name(kind.properties.iter()),
            key_properties: sorted_by_name(kind.key_properties().map(|(_, property)| property)),
        }
    }

    /// `key` has the fingerprints of the key properties and `fields` has all properties, both in
    /// the declared order.
    pub(crate) fn hash(
        &self,
        meta: VersionMeta<'_>,
        key: &[Fingerprint],
        fields: &[Field<'_>],
    ) -> Result<Hash, DatabaseError> {
        let mut hasher = Hasher::new();
        hasher.update(INTEGRITY_TAG);
        hash_with_length(&mut hasher, self.kind_name.as_bytes())?;
        hasher.update(&meta.version_id.to_le_bytes());
        hasher.update(&meta.fact_id.to_le_bytes());
        hasher.update(&meta.partition_id.to_le_bytes());
        hasher.update(&[u8::from(meta.retracted)]);
        hash_with_length(&mut hasher, meta.note.as_bytes())?;
        hasher.update(&meta.recorded_at.to_le_bytes());
        if meta.retracted {
            for &(position, property) in &self.key_properties {
                let fingerprint = key.get(position).ok_or_else(|| {
                    internal(format!("no key value for property '{}'", property.name))
                })?;
                hash_with_length(&mut hasher, property.name.as_bytes())?;
                hash_with_length(&mut hasher, fingerprint.as_bytes())?;
            }
        } else {
            for &(position, property) in &self.properties {
                let field = fields.get(position).ok_or_else(|| {
                    internal(format!("no field for property '{}'", property.name))
                })?;
                if let Some(fingerprint) = field.fingerprint {
                    hash_with_length(&mut hasher, property.name.as_bytes())?;
                    hash_value(&mut hasher, field.value, fingerprint)?;
                }
            }
        }
        Ok(hasher.finish())
    }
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
        // The modification time is left out, so that changing only it does not break integrity.
        Value::File { folder, path, meta } => {
            match folder {
                Some(name) => {
                    hasher.update(&[1]);
                    hash_with_length(hasher, name.as_bytes())?;
                }
                None => hasher.update(&[0]),
            }
            hash_with_length(hasher, path.as_bytes())?;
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

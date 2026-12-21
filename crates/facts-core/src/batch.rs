//! Column-oriented batch of facts or partition keys.

use std::error::Error;
use std::fmt;

use crate::schema::{Keep, KindId, Property, PropertyId, PropertyRole, PropertyType, Schema};
use crate::value::{FileMeta, Fingerprint, Hash, Timestamp, Value, value_matches};

/// An error returned when a fact batch, change set, filter, or partition key is invalid.
#[derive(Debug)]
pub struct ValueError {
    message: String,
}

impl ValueError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for ValueError {}

/// Identifies whether a row in a [`FactBatch`] is a fact of a kind or a partition key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Kind(KindId),
    PartitionKey,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PropertySpec {
    name: String,
    property_type: PropertyType,
    keep: Keep,
    role: PropertyRole,
}

impl PropertySpec {
    fn from_property(property: &Property) -> Self {
        Self {
            name: property.name.clone(),
            property_type: property.property_type,
            keep: property.keep,
            role: property.role,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Span {
    start: usize,
    len: usize,
}

#[derive(Debug, Clone, Copy)]
struct FileCell {
    folder: Option<Span>,
    path: Span,
    meta: FileMeta,
}

#[derive(Debug, Clone)]
enum Column {
    Integer(Vec<Option<i64>>),
    Timestamp(Vec<Option<Timestamp>>),
    Boolean(Vec<Option<bool>>),
    Text(Vec<Option<Span>>),
    Bytes(Vec<Option<Span>>),
    Hash(Vec<Option<Hash>>),
    Fingerprint(Vec<Option<Fingerprint>>),
    File(Vec<Option<FileCell>>),
}

impl Column {
    fn for_spec(spec: &PropertySpec) -> Self {
        match (spec.property_type, spec.keep) {
            (PropertyType::Timestamp, _) => Self::Timestamp(Vec::new()),
            (PropertyType::Boolean, _) => Self::Boolean(Vec::new()),
            (PropertyType::File, _) => Self::File(Vec::new()),
            (PropertyType::Text | PropertyType::Bytes, Keep::Hash) => Self::Hash(Vec::new()),
            (PropertyType::Text | PropertyType::Bytes, Keep::Fingerprint) => {
                Self::Fingerprint(Vec::new())
            }
            (PropertyType::Text, Keep::Value) => Self::Text(Vec::new()),
            (PropertyType::Bytes, Keep::Value) => Self::Bytes(Vec::new()),
            (PropertyType::Integer, _) => Self::Integer(Vec::new()),
        }
    }

    fn push_missing(&mut self) {
        match self {
            Self::Integer(cells) => cells.push(None),
            Self::Timestamp(cells) => cells.push(None),
            Self::Boolean(cells) => cells.push(None),
            Self::Text(cells) | Self::Bytes(cells) => cells.push(None),
            Self::Hash(cells) => cells.push(None),
            Self::Fingerprint(cells) => cells.push(None),
            Self::File(cells) => cells.push(None),
        }
    }

    fn clear(&mut self) {
        match self {
            Self::Integer(cells) => cells.clear(),
            Self::Timestamp(cells) => cells.clear(),
            Self::Boolean(cells) => cells.clear(),
            Self::Text(cells) | Self::Bytes(cells) => cells.clear(),
            Self::Hash(cells) => cells.clear(),
            Self::Fingerprint(cells) => cells.clear(),
            Self::File(cells) => cells.clear(),
        }
    }

    fn set(
        &mut self,
        row: usize,
        value: Value<'_>,
        text_buf: &mut String,
        byte_buf: &mut Vec<u8>,
    ) -> Result<(), ValueError> {
        match (self, value) {
            (Self::Integer(cells), Value::Missing) => write_cell(cells, row, None),
            (Self::Integer(cells), Value::Integer(v)) => write_cell(cells, row, Some(v)),
            (Self::Timestamp(cells), Value::Missing) => write_cell(cells, row, None),
            (Self::Timestamp(cells), Value::Timestamp(v)) => write_cell(cells, row, Some(v)),
            (Self::Boolean(cells), Value::Missing) => write_cell(cells, row, None),
            (Self::Boolean(cells), Value::Boolean(v)) => write_cell(cells, row, Some(v)),
            (Self::Text(cells) | Self::Bytes(cells), Value::Missing) => {
                write_cell(cells, row, None)
            }
            (Self::Text(cells), Value::Text(s)) => {
                let span = push_text(text_buf, s)?;
                write_cell(cells, row, Some(span))
            }
            (Self::Bytes(cells), Value::Bytes(b)) => {
                let span = push_bytes(byte_buf, b)?;
                write_cell(cells, row, Some(span))
            }
            (Self::Hash(cells), Value::Missing) => write_cell(cells, row, None),
            (Self::Hash(cells), Value::Hash(h)) => write_cell(cells, row, Some(h)),
            (Self::Fingerprint(cells), Value::Missing) => write_cell(cells, row, None),
            (Self::Fingerprint(cells), Value::Fingerprint(fp)) => write_cell(cells, row, Some(fp)),
            (Self::File(cells), Value::Missing) => write_cell(cells, row, None),
            (Self::File(cells), Value::File { folder, path, meta }) => {
                if meta.size < 0 {
                    return Err(ValueError::new("file size must not be negative"));
                }
                let folder_span = match folder {
                    Some(name) => Some(push_text(text_buf, name)?),
                    None => None,
                };
                let path_span = push_text(text_buf, path)?;
                write_cell(
                    cells,
                    row,
                    Some(FileCell {
                        folder: folder_span,
                        path: path_span,
                        meta,
                    }),
                )
            }
            (
                Self::Integer(_)
                | Self::Timestamp(_)
                | Self::Boolean(_)
                | Self::Text(_)
                | Self::Bytes(_)
                | Self::Hash(_)
                | Self::Fingerprint(_)
                | Self::File(_),
                _,
            ) => Err(ValueError::new("value type does not match column")),
        }
    }

    fn get<'a>(&self, row: usize, text_buf: &'a str, byte_buf: &'a [u8]) -> Option<Value<'a>> {
        match self {
            Self::Integer(cells) => Some(cells.get(row)?.map_or(Value::Missing, Value::Integer)),
            Self::Timestamp(cells) => {
                Some(cells.get(row)?.map_or(Value::Missing, Value::Timestamp))
            }
            Self::Boolean(cells) => Some(cells.get(row)?.map_or(Value::Missing, Value::Boolean)),
            Self::Text(cells) => match cells.get(row)? {
                Some(span) => read_text(text_buf, span).map(Value::Text),
                None => Some(Value::Missing),
            },
            Self::Bytes(cells) => match cells.get(row)? {
                Some(span) => read_bytes(byte_buf, span).map(Value::Bytes),
                None => Some(Value::Missing),
            },
            Self::Hash(cells) => Some(cells.get(row)?.map_or(Value::Missing, Value::Hash)),
            Self::Fingerprint(cells) => {
                Some(cells.get(row)?.map_or(Value::Missing, Value::Fingerprint))
            }
            Self::File(cells) => match cells.get(row)? {
                Some(cell) => {
                    let folder = match cell.folder.as_ref() {
                        Some(span) => Some(read_text(text_buf, span)?),
                        None => None,
                    };
                    let path = read_text(text_buf, &cell.path)?;
                    Some(Value::File {
                        folder,
                        path,
                        meta: cell.meta,
                    })
                }
                None => Some(Value::Missing),
            },
        }
    }
}

fn write_cell<T>(cells: &mut [Option<T>], row: usize, value: Option<T>) -> Result<(), ValueError> {
    let slot = cells
        .get_mut(row)
        .ok_or_else(|| ValueError::new("row index out of bounds"))?;
    *slot = value;
    Ok(())
}

fn push_text(buf: &mut String, text: &str) -> Result<Span, ValueError> {
    let start = buf.len();
    if start.checked_add(text.len()).is_none() {
        return Err(ValueError::new("text buffer capacity overflow"));
    }
    buf.push_str(text);
    Ok(Span {
        start,
        len: text.len(),
    })
}

fn read_text<'a>(buf: &'a str, span: &Span) -> Option<&'a str> {
    let end = span.start.checked_add(span.len)?;
    buf.get(span.start..end)
}

fn push_bytes(buf: &mut Vec<u8>, bytes: &[u8]) -> Result<Span, ValueError> {
    let start = buf.len();
    if start.checked_add(bytes.len()).is_none() {
        return Err(ValueError::new("byte buffer capacity overflow"));
    }
    buf.extend_from_slice(bytes);
    Ok(Span {
        start,
        len: bytes.len(),
    })
}

fn read_bytes<'a>(buf: &'a [u8], span: &Span) -> Option<&'a [u8]> {
    let end = span.start.checked_add(span.len)?;
    buf.get(span.start..end)
}

#[derive(Debug, Clone)]
struct KindTable {
    specs: Vec<PropertySpec>,
    columns: Vec<Column>,
    text_buf: String,
    byte_buf: Vec<u8>,
    row_count: usize,
}

impl KindTable {
    fn from_properties(properties: &[Property]) -> Self {
        let specs: Vec<PropertySpec> = properties.iter().map(PropertySpec::from_property).collect();
        let columns = specs.iter().map(Column::for_spec).collect();
        Self {
            specs,
            columns,
            text_buf: String::new(),
            byte_buf: Vec::new(),
            row_count: 0,
        }
    }

    fn add_row(&mut self) -> Option<usize> {
        let row = self.row_count;
        let next = row.checked_add(1)?;
        for column in &mut self.columns {
            column.push_missing();
        }
        self.row_count = next;
        Some(row)
    }

    fn set(
        &mut self,
        row: usize,
        property: PropertyId,
        value: Value<'_>,
    ) -> Result<(), ValueError> {
        let index = usize::try_from(property.0)
            .ok()
            .ok_or_else(|| ValueError::new(format!("unknown property id: {}", property.0)))?;
        let spec = self
            .specs
            .get(index)
            .ok_or_else(|| ValueError::new(format!("unknown property id: {}", property.0)))?;
        if !value_matches(spec.property_type, spec.keep, value) {
            return Err(ValueError::new(format!(
                "value does not match property {} ({:?}, {:?})",
                property.0, spec.property_type, spec.keep
            )));
        }
        let column = self
            .columns
            .get_mut(index)
            .ok_or_else(|| ValueError::new(format!("unknown property id: {}", property.0)))?;
        column.set(row, value, &mut self.text_buf, &mut self.byte_buf)
    }

    fn get(&self, row: usize, property: PropertyId) -> Option<Value<'_>> {
        let index = usize::try_from(property.0).ok()?;
        let column = self.columns.get(index)?;
        column.get(row, &self.text_buf, &self.byte_buf)
    }

    fn clear(&mut self) {
        for column in &mut self.columns {
            column.clear();
        }
        self.text_buf.clear();
        self.byte_buf.clear();
        self.row_count = 0;
    }

    fn matches_properties(&self, properties: &[Property]) -> bool {
        if self.specs.len() != properties.len() {
            return false;
        }
        self.specs
            .iter()
            .zip(properties.iter())
            .all(|(spec, prop)| *spec == PropertySpec::from_property(prop))
    }
}

#[derive(Debug, Clone, Copy)]
enum RowEntry {
    Valid { kind: RowKind, table_row: usize },
    InvalidKind,
}

/// Facts or keys of any kinds. Inside, each kind has one array per property.
#[derive(Debug)]
pub struct FactBatch {
    kinds: Vec<KindTable>,
    partition_key: KindTable,
    rows: Vec<RowEntry>,
}

impl FactBatch {
    /// Copies the property types, so it does not depend on the schema afterwards.
    #[must_use]
    pub fn new(schema: &Schema) -> Self {
        let kinds = schema
            .kinds()
            .iter()
            .map(|kind| KindTable::from_properties(&kind.properties))
            .collect();
        let partition_key = KindTable::from_properties(schema.partition_properties());
        Self {
            kinds,
            partition_key,
            rows: Vec::new(),
        }
    }

    /// Starts a new row of `kind` with every property initially missing.
    pub fn add(&mut self, kind: RowKind) {
        let entry = match self.table_mut(kind) {
            Some(table) => match table.add_row() {
                Some(table_row) => RowEntry::Valid { kind, table_row },
                None => RowEntry::InvalidKind,
            },
            None => RowEntry::InvalidKind,
        };
        self.rows.push(entry);
    }

    /// Sets `property` on the last added row.
    pub fn set(&mut self, property: PropertyId, value: Value<'_>) -> Result<(), ValueError> {
        let entry = self
            .rows
            .last()
            .copied()
            .ok_or_else(|| ValueError::new("cannot set a property before adding a row"))?;
        match entry {
            RowEntry::Valid { kind, table_row } => {
                let table = self
                    .table_mut(kind)
                    .ok_or_else(|| ValueError::new("last row has an invalid kind"))?;
                table.set(table_row, property, value)
            }
            RowEntry::InvalidKind => Err(ValueError::new("last row has an invalid kind")),
        }
    }

    /// Removes all rows while keeping the copied schema layout.
    pub fn clear(&mut self) {
        for table in &mut self.kinds {
            table.clear();
        }
        self.partition_key.clear();
        self.rows.clear();
    }

    /// Returns the number of rows in the batch.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Returns `true` when the batch contains no rows.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Returns the kind of `row`, or `None` if `row` is out of range or invalid.
    #[must_use]
    pub fn row_kind(&self, row: usize) -> Option<RowKind> {
        match self.rows.get(row)? {
            RowEntry::Valid { kind, .. } => Some(*kind),
            RowEntry::InvalidKind => None,
        }
    }

    /// Returns the value of `property` on `row`, or `None` if `row` or `property` is invalid.
    #[must_use]
    pub fn get(&self, row: usize, property: PropertyId) -> Option<Value<'_>> {
        match self.rows.get(row)? {
            RowEntry::Valid { kind, table_row } => {
                let table = self.table(*kind)?;
                table.get(*table_row, property)
            }
            RowEntry::InvalidKind => None,
        }
    }

    pub(crate) fn clone_internal(&self) -> Self {
        Self {
            kinds: self.kinds.clone(),
            partition_key: self.partition_key.clone(),
            rows: self.rows.clone(),
        }
    }

    pub(crate) fn matches_schema(&self, schema: &Schema) -> bool {
        if self.kinds.len() != schema.kinds().len() {
            return false;
        }
        if !self
            .partition_key
            .matches_properties(schema.partition_properties())
        {
            return false;
        }
        self.kinds
            .iter()
            .zip(schema.kinds().iter())
            .all(|(table, kind)| table.matches_properties(&kind.properties))
    }

    pub(crate) fn kind_matches_properties(&self, kind: KindId, properties: &[Property]) -> bool {
        let Some(index) = usize::try_from(kind.0).ok() else {
            return false;
        };
        let Some(table) = self.kinds.get(index) else {
            return false;
        };
        table.matches_properties(properties)
    }

    pub(crate) fn partition_key_matches_properties(&self, properties: &[Property]) -> bool {
        self.partition_key.matches_properties(properties)
    }

    fn table(&self, kind: RowKind) -> Option<&KindTable> {
        match kind {
            RowKind::Kind(id) => {
                let index = usize::try_from(id.0).ok()?;
                self.kinds.get(index)
            }
            RowKind::PartitionKey => Some(&self.partition_key),
        }
    }

    fn table_mut(&mut self, kind: RowKind) -> Option<&mut KindTable> {
        match kind {
            RowKind::Kind(id) => {
                let index = usize::try_from(id.0).ok()?;
                self.kinds.get_mut(index)
            }
            RowKind::PartitionKey => Some(&mut self.partition_key),
        }
    }
}

/// One fact or key in a [`FactBatch`].
#[derive(Debug, Clone, Copy)]
pub struct BatchRow<'a> {
    pub batch: &'a FactBatch,
    pub row: usize,
}

//! Column-oriented batch of facts or partition keys.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use crate::schema::{Keep, KindId, Property, PropertyId, PropertyType, Schema};
use crate::validation::{unknown_kind, value_of};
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

#[derive(Debug)]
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
    fn for_property(property: &Property) -> Self {
        match (property.property_type, property.keep) {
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

#[derive(Debug)]
struct KindTable {
    columns: Vec<Column>,
    text_buf: String,
    byte_buf: Vec<u8>,
    row_count: usize,
}

impl KindTable {
    fn from_properties(properties: &[Property]) -> Self {
        Self {
            columns: properties.iter().map(Column::for_property).collect(),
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
        let column = self
            .columns
            .get_mut(property.index())
            .ok_or_else(|| unknown_property(property))?;
        column.set(row, value, &mut self.text_buf, &mut self.byte_buf)
    }

    fn get(&self, row: usize, property: PropertyId) -> Option<Value<'_>> {
        let column = self.columns.get(property.index())?;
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
}

fn unknown_row_kind(kind: RowKind) -> ValueError {
    match kind {
        RowKind::Kind(id) => unknown_kind(id),
        RowKind::PartitionKey => ValueError::new("the schema has no partition key"),
    }
}

fn unknown_property(id: PropertyId) -> ValueError {
    ValueError::new(format!("unknown property id: {}", id.0))
}

#[derive(Debug, Clone, Copy)]
struct RowEntry {
    kind: RowKind,
    table_row: usize,
}

/// Facts or keys of any kinds. Inside, each kind has one array per property.
#[derive(Debug)]
pub struct FactBatch {
    schema: Arc<Schema>,
    kinds: Vec<KindTable>,
    partition_key: KindTable,
    rows: Vec<RowEntry>,
}

impl FactBatch {
    /// Creates an empty batch for facts and partition keys of `schema`.
    #[must_use]
    pub fn new(schema: &Arc<Schema>) -> Self {
        let kinds = schema
            .kinds()
            .iter()
            .map(|kind| KindTable::from_properties(&kind.properties))
            .collect();
        Self {
            schema: Arc::clone(schema),
            kinds,
            partition_key: KindTable::from_properties(schema.partition_properties()),
            rows: Vec::new(),
        }
    }

    /// Starts a new row of `kind` with every property initially missing. Adds nothing if the
    /// schema has no such kind.
    pub fn add(&mut self, kind: RowKind) -> Result<(), ValueError> {
        let table = self.table_mut(kind).ok_or_else(|| unknown_row_kind(kind))?;
        let table_row = table
            .add_row()
            .ok_or_else(|| ValueError::new("too many rows in a batch"))?;
        self.rows.push(RowEntry { kind, table_row });
        Ok(())
    }

    /// Sets `property` on the last added row.
    pub fn set(&mut self, property: PropertyId, value: Value<'_>) -> Result<(), ValueError> {
        let RowEntry { kind, table_row } = self
            .rows
            .last()
            .copied()
            .ok_or_else(|| ValueError::new("cannot set a property before adding a row"))?;
        let expected = self
            .properties(kind)
            .and_then(|properties| properties.get(property.index()))
            .ok_or_else(|| unknown_property(property))?;
        if !value_matches(expected.property_type, expected.keep, value) {
            return Err(ValueError::new(format!(
                "value does not match property {} ({:?}, {:?})",
                property.0, expected.property_type, expected.keep
            )));
        }
        let table = self.table_mut(kind).ok_or_else(|| unknown_row_kind(kind))?;
        table.set(table_row, property, value)
    }

    /// Removes all rows and keeps the schema.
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

    /// Returns the kind of `row`, or `None` if `row` is out of range.
    #[must_use]
    pub fn row_kind(&self, row: usize) -> Option<RowKind> {
        self.rows.get(row).map(|entry| entry.kind)
    }

    /// Returns the value of `property` on `row`, or `None` if either is out of range.
    #[must_use]
    pub fn get(&self, row: usize, property: PropertyId) -> Option<Value<'_>> {
        let RowEntry { kind, table_row } = *self.rows.get(row)?;
        self.table(kind)?.get(table_row, property)
    }

    pub(crate) fn schema(&self) -> &Arc<Schema> {
        &self.schema
    }

    /// Appends a copy of `source` as a row of `kind`. `properties` holds the ids of each property in
    /// the source and here.
    pub(crate) fn add_copy(
        &mut self,
        kind: RowKind,
        source: BatchRow<'_>,
        properties: impl Iterator<Item = (PropertyId, PropertyId)>,
    ) -> Result<(), ValueError> {
        self.add(kind)?;
        for (from, to) in properties {
            self.set(to, value_of(source, from)?)?;
        }
        Ok(())
    }

    fn properties(&self, kind: RowKind) -> Option<&[Property]> {
        match kind {
            RowKind::Kind(id) => self.schema.kind(id).map(|kind| kind.properties.as_slice()),
            RowKind::PartitionKey => Some(self.schema.partition_properties()),
        }
    }

    fn table(&self, kind: RowKind) -> Option<&KindTable> {
        match kind {
            RowKind::Kind(id) => self.kinds.get(id.index()),
            RowKind::PartitionKey => Some(&self.partition_key),
        }
    }

    fn table_mut(&mut self, kind: RowKind) -> Option<&mut KindTable> {
        match kind {
            RowKind::Kind(id) => self.kinds.get_mut(id.index()),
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

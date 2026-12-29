//! Column-oriented batch of facts or partition keys.

use std::error::Error;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use crate::relative_path::RelativePath;
use crate::schema::{
    Keep, KindId, Property, PropertyId, PropertyType, Schema, properties_with_ids,
};
use crate::validation::{fact_kind_of, unknown_kind, value_of};
use crate::value::{
    FileMeta, FileOrigin, FileWriterId, Fingerprint, Hash, Timestamp, Value, value_matches,
};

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

/// Where a text or some bytes are in the buffer of their table.
#[derive(Debug, Clone, Copy)]
struct Span {
    start: usize,
    end: usize,
}

impl Span {
    const EMPTY: Self = Self { start: 0, end: 0 };

    fn range(self) -> Range<usize> {
        self.start..self.end
    }
}

#[derive(Debug, Clone, Copy)]
struct FileCell {
    origin: OriginCell,
    path: Span,
    meta: FileMeta,
}

/// A [`FileOrigin`] whose text is in the table.
#[derive(Debug, Clone, Copy)]
enum OriginCell {
    InputFolder(Span),
    Written { by: FileWriterId, index: u32 },
}

impl FileCell {
    const EMPTY: Self = Self {
        origin: OriginCell::InputFolder(Span::EMPTY),
        path: Span::EMPTY,
        meta: FileMeta {
            size: 0,
            modified_at: Timestamp(0),
            hash: EMPTY_HASH,
            hash_again: false,
        },
    };
}

const EMPTY_HASH: Hash = Hash([0; 32]);

/// The values of one property. The table knows which of them are present; the others are leftovers.
#[derive(Debug)]
enum Column {
    Integer(Vec<i64>),
    Timestamp(Vec<Timestamp>),
    Boolean(Vec<bool>),
    Text(Vec<Span>),
    Bytes(Vec<Span>),
    Hash(Vec<Hash>),
    Fingerprint(Vec<Fingerprint>),
    File(Vec<FileCell>),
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

    fn resize(&mut self, capacity: usize) {
        match self {
            Self::Integer(values) => values.resize(capacity, 0),
            Self::Timestamp(values) => values.resize(capacity, Timestamp(0)),
            Self::Boolean(values) => values.resize(capacity, false),
            Self::Text(values) | Self::Bytes(values) => values.resize(capacity, Span::EMPTY),
            Self::Hash(values) => values.resize(capacity, EMPTY_HASH),
            Self::Fingerprint(values) => values.resize(capacity, Fingerprint::EMPTY),
            Self::File(values) => values.resize(capacity, FileCell::EMPTY),
        }
    }

    /// `value` must not be missing.
    fn write(
        &mut self,
        row: usize,
        value: Value<'_>,
        texts: &mut String,
        bytes: &mut Vec<u8>,
    ) -> Result<(), ValueError> {
        match (self, value) {
            (Self::Integer(values), Value::Integer(value)) => write_at(values, row, value),
            (Self::Timestamp(values), Value::Timestamp(value)) => write_at(values, row, value),
            (Self::Boolean(values), Value::Boolean(value)) => write_at(values, row, value),
            (Self::Text(values), Value::Text(value)) => {
                write_at(values, row, push_text(texts, value))
            }
            (Self::Bytes(values), Value::Bytes(value)) => {
                write_at(values, row, push_bytes(bytes, value))
            }
            (Self::Hash(values), Value::Hash(value)) => write_at(values, row, value),
            (Self::Fingerprint(values), Value::Fingerprint(value)) => write_at(values, row, value),
            (Self::File(values), Value::File { origin, path, meta }) => {
                if meta.size < 0 {
                    return Err(ValueError::new("file size must not be negative"));
                }
                let cell = FileCell {
                    origin: match origin {
                        FileOrigin::InputFolder(name) => {
                            OriginCell::InputFolder(push_text(texts, name))
                        }
                        FileOrigin::Written { by, index } => OriginCell::Written { by, index },
                    },
                    path: push_text(texts, path.as_str()),
                    meta,
                };
                write_at(values, row, cell)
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

    /// The caller checks that the value is present.
    fn read<'a>(&self, row: usize, texts: &'a str, bytes: &'a [u8]) -> Option<Value<'a>> {
        Some(match self {
            Self::Integer(values) => Value::Integer(*values.get(row)?),
            Self::Timestamp(values) => Value::Timestamp(*values.get(row)?),
            Self::Boolean(values) => Value::Boolean(*values.get(row)?),
            Self::Text(values) => Value::Text(texts.get(values.get(row)?.range())?),
            Self::Bytes(values) => Value::Bytes(bytes.get(values.get(row)?.range())?),
            Self::Hash(values) => Value::Hash(*values.get(row)?),
            Self::Fingerprint(values) => Value::Fingerprint(*values.get(row)?),
            Self::File(values) => {
                let cell = values.get(row)?;
                Value::File {
                    origin: match cell.origin {
                        OriginCell::InputFolder(name) => {
                            FileOrigin::InputFolder(texts.get(name.range())?)
                        }
                        OriginCell::Written { by, index } => FileOrigin::Written { by, index },
                    },
                    path: RelativePath::of_checked(texts.get(cell.path.range())?),
                    meta: cell.meta,
                }
            }
        })
    }
}

fn write_at<T>(values: &mut [T], row: usize, value: T) -> Result<(), ValueError> {
    let slot = values
        .get_mut(row)
        .ok_or_else(|| ValueError::new("row index out of bounds"))?;
    *slot = value;
    Ok(())
}

fn push_text(buffer: &mut String, text: &str) -> Span {
    let start = buffer.len();
    buffer.push_str(text);
    Span {
        start,
        end: buffer.len(),
    }
}

fn push_bytes(buffer: &mut Vec<u8>, bytes: &[u8]) -> Span {
    let start = buffer.len();
    buffer.extend_from_slice(bytes);
    Span {
        start,
        end: buffer.len(),
    }
}

const FIRST_CAPACITY: usize = 4;
const BITS_PER_WORD: usize = 64;

/// The facts of one kind, or the partition keys.
#[derive(Debug)]
struct KindTable {
    /// How many facts there are.
    row_count: usize,
    /// How many facts `present` and each of `columns` have room for.
    capacity: usize,
    /// One bit for each property of each fact, which tells whether it has a value. Each fact starts
    /// a new word.
    present: Vec<u64>,
    columns: Vec<Column>,
    /// The texts of all columns.
    texts: String,
    /// The bytes of all columns.
    bytes: Vec<u8>,
}

impl KindTable {
    fn from_properties(properties: &[Property]) -> Self {
        Self {
            row_count: 0,
            capacity: 0,
            present: Vec::new(),
            columns: properties.iter().map(Column::for_property).collect(),
            texts: String::new(),
            bytes: Vec::new(),
        }
    }

    /// Adds a fact without values and returns its row, or `None` if there are too many.
    fn add_row(&mut self) -> Option<usize> {
        let row = self.row_count;
        let next_row = row.checked_add(1)?;
        if next_row > self.capacity {
            self.grow()?;
        }
        let words = self.first_word(row)?..self.first_word(next_row)?;
        self.present.get_mut(words)?.fill(0);
        self.row_count = next_row;
        Some(row)
    }

    /// Makes room for more facts. Nothing else resizes the arrays.
    fn grow(&mut self) -> Option<()> {
        let capacity = self.capacity.checked_mul(2)?.max(FIRST_CAPACITY);
        let words = self.first_word(capacity)?;
        self.present.resize(words, 0);
        for column in &mut self.columns {
            column.resize(capacity);
        }
        self.capacity = capacity;
        Some(())
    }

    fn set(
        &mut self,
        row: usize,
        property: PropertyId,
        value: Value<'_>,
    ) -> Result<(), ValueError> {
        let unknown = || unknown_property(property);
        let (word, bit) = self.presence_bit(row, property).ok_or_else(unknown)?;
        let word = self.present.get_mut(word).ok_or_else(unknown)?;
        let column = self.columns.get_mut(property.index()).ok_or_else(unknown)?;
        if value == Value::Missing {
            *word &= !bit;
        } else {
            column.write(row, value, &mut self.texts, &mut self.bytes)?;
            *word |= bit;
        }
        Ok(())
    }

    fn get(&self, row: usize, property: PropertyId) -> Option<Value<'_>> {
        let column = self.columns.get(property.index())?;
        if row >= self.row_count {
            return None;
        }
        let (word, bit) = self.presence_bit(row, property)?;
        if self.present.get(word)? & bit == 0 {
            return Some(Value::Missing);
        }
        column.read(row, &self.texts, &self.bytes)
    }

    /// Removes the facts and keeps the room for them.
    fn clear(&mut self) {
        self.row_count = 0;
        self.texts.clear();
        self.bytes.clear();
    }

    /// Where the presence bits of `row` start.
    fn first_word(&self, row: usize) -> Option<usize> {
        row.checked_mul(self.columns.len().div_ceil(BITS_PER_WORD))
    }

    /// The word that holds the presence bit of a value, and that bit in it.
    fn presence_bit(&self, row: usize, property: PropertyId) -> Option<(usize, u64)> {
        let index = property.index();
        let word = self.first_word(row)?.checked_add(index / BITS_PER_WORD)?;
        let position = u32::try_from(index % BITS_PER_WORD).ok()?;
        Some((word, 1_u64.checked_shl(position)?))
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
        let table = self.table_mut(kind)?;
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
        let table = self.table_mut(kind)?;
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

    /// Returns the schema that the rows follow.
    #[must_use]
    pub fn schema(&self) -> &Arc<Schema> {
        &self.schema
    }

    /// Appends a copy of the fact `source`, whose batch must have the same schema.
    pub(crate) fn add_copy(&mut self, source: BatchRow<'_>) -> Result<(), ValueError> {
        let (kind_id, kind) = fact_kind_of(source)?;
        self.add(RowKind::Kind(kind_id))?;
        for (id, _) in properties_with_ids(&kind.properties) {
            let value = value_of(source, id)?;
            if value != Value::Missing {
                self.set(id, value)?;
            }
        }
        Ok(())
    }

    /// Appends a copy of only the key of the fact `source`, whose batch must have the same schema.
    pub(crate) fn add_key_copy(&mut self, source: BatchRow<'_>) -> Result<(), ValueError> {
        let (kind_id, kind) = fact_kind_of(source)?;
        self.add(RowKind::Kind(kind_id))?;
        kind.key_properties()
            .try_for_each(|(id, _)| self.set(id, value_of(source, id)?))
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

    fn table_mut(&mut self, kind: RowKind) -> Result<&mut KindTable, ValueError> {
        match kind {
            RowKind::Kind(id) => self
                .kinds
                .get_mut(id.index())
                .ok_or_else(|| unknown_kind(id)),
            RowKind::PartitionKey => Ok(&mut self.partition_key),
        }
    }
}

/// One fact or key in a [`FactBatch`].
#[derive(Debug, Clone, Copy)]
pub struct BatchRow<'a> {
    pub batch: &'a FactBatch,
    pub row: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::PropertyRole;

    type TestResult = Result<(), Box<dyn Error>>;

    /// A batch without rows. Its only kind has these properties, all optional.
    fn batch_of(properties: &[(PropertyType, Keep)]) -> Result<FactBatch, Box<dyn Error>> {
        let mut schema = Schema::default();
        let kind = schema.add_kind("kind")?;
        for (index, &(property_type, keep)) in properties.iter().enumerate() {
            schema.add_property(
                kind,
                Property {
                    name: format!("property {index}"),
                    property_type,
                    keep,
                    role: PropertyRole::Optional,
                },
            )?;
        }
        Ok(FactBatch::new(&Arc::new(schema)))
    }

    const KIND: RowKind = RowKind::Kind(KindId(0));

    /// One property of each column type, with a value for it.
    fn every_column() -> (Vec<(PropertyType, Keep)>, Vec<Value<'static>>) {
        let hash = Hash([7; 32]);
        [
            (
                (PropertyType::Integer, Keep::Value),
                Value::Integer(i64::MIN),
            ),
            (
                (PropertyType::Timestamp, Keep::Value),
                Value::Timestamp(Timestamp(-1)),
            ),
            ((PropertyType::Boolean, Keep::Value), Value::Boolean(true)),
            ((PropertyType::Text, Keep::Value), Value::Text("text")),
            ((PropertyType::Bytes, Keep::Value), Value::Bytes(b"\xff")),
            ((PropertyType::Text, Keep::Hash), Value::Hash(hash)),
            (
                (PropertyType::Bytes, Keep::Fingerprint),
                Value::Fingerprint(Fingerprint::EMPTY),
            ),
            (
                (PropertyType::File, Keep::Value),
                Value::File {
                    origin: FileOrigin::InputFolder("folder"),
                    path: RelativePath::of_checked("path"),
                    meta: FileMeta {
                        size: 1,
                        modified_at: Timestamp(2),
                        hash,
                        hash_again: false,
                    },
                },
            ),
        ]
        .into_iter()
        .unzip()
    }

    fn set_all(batch: &mut FactBatch, values: &[Value<'_>]) -> Result<(), ValueError> {
        for (id, &value) in (0..=u32::MAX).map(PropertyId).zip(values) {
            batch.set(id, value)?;
        }
        Ok(())
    }

    /// Checks every property of `row`, and that there are no others.
    fn assert_row(batch: &FactBatch, row: usize, expected: &[Value<'_>]) {
        let mut ids = (0..=u32::MAX).map(PropertyId);
        for (id, &value) in ids.by_ref().zip(expected) {
            assert_eq!(batch.get(row, id), Some(value), "row {row}, {id:?}");
        }
        assert_eq!(ids.next().and_then(|id| batch.get(row, id)), None);
    }

    #[test]
    fn values_survive_growing() -> TestResult {
        let (properties, values) = every_column();
        let mut batch = batch_of(&properties)?;
        for _ in 0..=FIRST_CAPACITY {
            batch.add(KIND)?;
            set_all(&mut batch, &values)?;
        }
        for row in 0..batch.len() {
            assert_row(&batch, row, &values);
        }
        Ok(())
    }

    #[test]
    fn a_cleared_value_cannot_be_read() -> TestResult {
        let (properties, values) = every_column();
        let missing = vec![Value::Missing; values.len()];
        let mut batch = batch_of(&properties)?;
        batch.add(KIND)?;
        assert_row(&batch, 0, &missing);
        set_all(&mut batch, &values)?;
        assert_row(&batch, 0, &values);

        // The same place gets used again, first without values.
        batch.clear();
        assert_eq!(batch.get(0, PropertyId(0)), None);
        batch.add(KIND)?;
        assert_row(&batch, 0, &missing);

        set_all(&mut batch, &values)?;
        set_all(&mut batch, &missing)?;
        assert_row(&batch, 0, &missing);
        Ok(())
    }

    #[test]
    fn a_refused_value_leaves_the_old_one() -> TestResult {
        let mut batch = batch_of(&[(PropertyType::Integer, Keep::Value)])?;
        batch.add(KIND)?;
        assert!(batch.set(PropertyId(0), Value::Text("1")).is_err());
        assert_row(&batch, 0, &[Value::Missing]);
        batch.set(PropertyId(0), Value::Integer(1))?;
        assert!(batch.set(PropertyId(0), Value::Text("1")).is_err());
        assert_row(&batch, 0, &[Value::Integer(1)]);
        Ok(())
    }

    #[test]
    fn a_kind_can_have_more_properties_than_a_word_has_bits() -> TestResult {
        for count in [63, 64, 65, 128, 130] {
            let mut batch = batch_of(&vec![(PropertyType::Integer, Keep::Value); count])?;
            // Each row has a value for every third property, starting at another one.
            let expected = |row: usize| -> Vec<Value<'static>> {
                (0_i64..)
                    .zip(row % 3..)
                    .take(count)
                    .map(|(value, position)| match position % 3 {
                        0 => Value::Integer(value),
                        _ => Value::Missing,
                    })
                    .collect()
            };
            for row in 0..10 {
                batch.add(KIND)?;
                set_all(&mut batch, &expected(row))?;
            }
            for row in 0..10 {
                assert_row(&batch, row, &expected(row));
            }
            assert_eq!(batch.get(10, PropertyId(0)), None);
        }
        Ok(())
    }

    #[test]
    fn a_kind_without_properties_has_rows() -> TestResult {
        let mut batch = batch_of(&[])?;
        batch.add(KIND)?;
        batch.add(KIND)?;
        assert_eq!(batch.len(), 2);
        assert_row(&batch, 1, &[]);
        Ok(())
    }
}

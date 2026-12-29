//! Reading facts returned by queries.

use std::mem::MaybeUninit;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use facts_core::{
    AttemptId, Chunk, FactBatch, FileOrigin, Fingerprint, InputId, Keep, KindId, Property,
    PropertyId, PropertyType, RelativePath, Rule, RuleId, Value,
};

use crate::error::{FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{EngineHandle, Folders};
use crate::reports::{Page, Report};
use crate::types::{
    FactsAttemptId, FactsFileValue, FactsHash, FactsInputId, FactsKindId, FactsPropertyId,
    FactsTimestamp, bytes_to_facts_text,
};

/// Immutable result of a query, owned by the caller and freed with `facts_data_free`.
///
/// It can be read until its engine is closed. After that its getters fail with
/// `FACTS_ERROR_INVALID_HANDLE`, but pointers they returned earlier stay valid until it is freed.
///
/// It holds row sets, numbered from 0. All rows of a row set have the same properties, and the
/// getters find a value by its row and property. A page of current facts has only row set 0,
/// whose rows are the facts. In a page of a report, such as of collisions, row set 0 has a row for each
/// of its items, whose getter tells where the other facts are. A page of changed files has no facts but
/// the keys of jobs, and one of facts by file has a row set for each kind. The data of a claimed chunk has the facts that its jobs read:
/// `facts_input_row` tells where they are.
pub struct FactsData {
    row_sets: Vec<RowSet>,
    /// The claimed jobs, if this is the data of a chunk.
    jobs: Option<ClaimedJobs>,
    /// What the rows are, if this is a page of a report.
    pub(crate) report: Option<Report>,
    folders: Folders,
    engine: Arc<EngineHandle>,
}

/// Facts of one kind.
struct RowSet {
    facts: Arc<FactBatch>,
    kind: KindId,
    /// For each property, what its getter hands out pointers to but `facts` does not hold.
    derived: Vec<Derived>,
}

impl RowSet {
    fn new(facts: Arc<FactBatch>, kind: KindId) -> Result<Self, Failure> {
        let derived = facts
            .schema()
            .kind(kind)
            .ok_or_else(|| Failure::internal("the kind of a row set is unknown".to_owned()))?
            .properties
            .iter()
            .map(|property| Derived::new(property, facts.len()))
            .collect();
        Ok(Self {
            facts,
            kind,
            derived,
        })
    }

    fn property(&self, id: PropertyId) -> Option<&Property> {
        self.facts.schema().kind(self.kind)?.property(id)
    }
}

/// A job, and where the facts are that it reads.
struct ClaimedJob {
    attempt: AttemptId,
    /// For each input of the rule, the rows of its row set that the job reads.
    inputs: Vec<Vec<u32>>,
}

/// The jobs of a chunk, which are all of one rule.
struct ClaimedJobs {
    rule: RuleId,
    jobs: Vec<ClaimedJob>,
}

/// Where a row is in a `FactsData`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsRow {
    /// Number of the row set, see `FactsData`.
    pub row_set: u32,
    /// Number of the row within the row set, from 0.
    pub row: u32,
}

/// Values that are made on the first read, one cell for each row. A cell never changes or moves once
/// it is set, so pointers into it stay valid until the data is freed. Several threads may read it.
enum Derived {
    None,
    FullPaths(Vec<OnceLock<String>>),
    Fingerprints(Vec<OnceLock<Fingerprint>>),
}

impl Derived {
    fn new(property: &Property, rows: usize) -> Self {
        if property.property_type == PropertyType::File {
            Self::FullPaths((0..rows).map(|_| OnceLock::new()).collect())
        } else if property.keep == Keep::Fingerprint {
            Self::Fingerprints((0..rows).map(|_| OnceLock::new()).collect())
        } else {
            Self::None
        }
    }
}

impl std::fmt::Debug for FactsData {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("FactsData").finish_non_exhaustive()
    }
}

/// A value of a [`FactsData`] that is not missing.
struct Cell<'a> {
    data: &'a FactsData,
    row_set: &'a RowSet,
    value: Value<'a>,
    property: PropertyId,
    row: usize,
}

impl FactsData {
    pub(crate) fn from_page(
        page: Page,
        folders: Folders,
        engine: Arc<EngineHandle>,
    ) -> Result<Self, Failure> {
        let row_sets = page
            .row_sets
            .into_iter()
            .map(|(kind, facts)| RowSet::new(Arc::new(facts), kind));
        Ok(Self {
            row_sets: row_sets.collect::<Result<_, _>>()?,
            jobs: None,
            report: page.report,
            folders,
            engine,
        })
    }

    /// `rule` is the one whose jobs `chunk` has.
    pub(crate) fn from_chunk(
        chunk: &Chunk,
        (rule_id, rule): (RuleId, &Rule),
        folders: Folders,
        engine: Arc<EngineHandle>,
    ) -> Result<Self, Failure> {
        // Row set `i` has the facts that the jobs read for input `i`.
        let row_sets = rule
            .inputs_with_ids()
            .map(|(id, input)| {
                let facts = chunk.input_facts(id).ok_or_else(|| {
                    Failure::internal("a chunk lacks an input of its rule".to_owned())
                })?;
                RowSet::new(Arc::clone(facts), input.kind)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let rows_of = |job: usize, input: InputId| -> Result<Vec<u32>, Failure> {
            chunk
                .input_rows(job, input)
                .iter()
                .map(|&row| {
                    u32::try_from(row)
                        .map_err(|err| Failure::internal(format!("a row exceeds u32: {err}")))
                })
                .collect()
        };
        let jobs = chunk
            .jobs()
            .iter()
            .enumerate()
            .map(|(index, job)| {
                let inputs = rule
                    .inputs_with_ids()
                    .map(|(input, _)| rows_of(index, input))
                    .collect::<Result<_, _>>()?;
                Ok(ClaimedJob {
                    attempt: job.attempt,
                    inputs,
                })
            })
            .collect::<Result<_, Failure>>()?;
        Ok(Self {
            row_sets,
            jobs: Some(ClaimedJobs {
                rule: rule_id,
                jobs,
            }),
            report: None,
            folders,
            engine,
        })
    }

    fn require_open(&self) -> Result<(), Failure> {
        if self.engine.gate.is_closed() {
            return Err(Failure::invalid_handle("The engine of `data` was closed"));
        }
        Ok(())
    }

    /// Every getter finds its rows here, so none of them works after the engine was closed.
    fn require_row_set(&self, row_set: u32) -> Result<&RowSet, Failure> {
        self.require_open()?;
        usize::try_from(row_set)
            .ok()
            .and_then(|index| self.row_sets.get(index))
            .ok_or_else(|| Failure::invalid_argument("`row_set` is out of range"))
    }

    fn require_jobs(&self) -> Result<&ClaimedJobs, Failure> {
        self.require_open()?;
        self.jobs
            .as_ref()
            .ok_or_else(|| Failure::invalid_argument("`data` is not of a claimed chunk"))
    }

    fn require_job(&self, job: u32) -> Result<&ClaimedJob, Failure> {
        let jobs = &self.require_jobs()?.jobs;
        usize::try_from(job)
            .ok()
            .and_then(|index| jobs.get(index))
            .ok_or_else(|| Failure::invalid_argument("`job` is out of range"))
    }

    /// Returns the rows of the row set of `input` that the job reads.
    fn input_rows(&self, job: u32, input: FactsInputId) -> Result<&[u32], Failure> {
        if self.require_jobs()?.rule != input.rule.into() {
            return Err(Failure::invalid_argument("`input` is of another rule"));
        }
        let inputs = &self.require_job(job)?.inputs;
        usize::try_from(input.number)
            .ok()
            .and_then(|index| inputs.get(index))
            .map(Vec::as_slice)
            .ok_or_else(|| Failure::invalid_argument("`input` is out of range"))
    }

    /// Returns `None` if the value is missing. Fails if the getter does not read such properties.
    fn cell(
        &self,
        row: FactsRow,
        property: FactsPropertyId,
        reads: impl FnOnce(&Property) -> bool,
        wrong_type: &'static str,
    ) -> Result<Option<Cell<'_>>, Failure> {
        let row_set = self.require_row_set(row.row_set)?;
        let id = PropertyId::from(property);
        let property = row_set
            .property(id)
            .ok_or_else(|| Failure::invalid_argument("`property` is out of range"))?;
        let row = usize::try_from(row.row).unwrap_or(usize::MAX);
        let value = row_set
            .facts
            .get(row, id)
            .ok_or_else(|| Failure::invalid_argument("`row` is out of range"))?;
        if !reads(property) {
            return Err(Failure::invalid_argument(wrong_type));
        }
        Ok((value != Value::Missing).then_some(Cell {
            data: self,
            row_set,
            value,
            property: id,
            row,
        }))
    }

    fn full_path(&self, origin: FileOrigin<'_>, path: RelativePath<'_>) -> String {
        let full_path = match origin {
            FileOrigin::InputFolder(name) => match self.folders.input.path_of(name) {
                Ok(Some(root)) => Path::new(root).join(path.as_str()),
                Ok(None) | Err(_) => return String::new(),
            },
            FileOrigin::Written { by, index } => self.folders.written.path_of(by, index, path),
        };
        full_path.to_string_lossy().into_owned()
    }
}

impl<'a> Cell<'a> {
    fn full_path(&self, origin: FileOrigin<'_>, path: RelativePath<'_>) -> Option<&'a str> {
        match self.row_set.derived.get(self.property.index())? {
            Derived::FullPaths(cells) => Some(
                cells
                    .get(self.row)?
                    .get_or_init(|| self.data.full_path(origin, path)),
            ),
            Derived::None | Derived::Fingerprints(_) => None,
        }
    }

    fn fingerprint(&self, fingerprint: Fingerprint) -> Option<&'a [u8]> {
        match self.row_set.derived.get(self.property.index())? {
            Derived::Fingerprints(cells) => {
                Some(cells.get(self.row)?.get_or_init(|| fingerprint).as_bytes())
            }
            Derived::None | Derived::FullPaths(_) => None,
        }
    }
}

/// Does the work of a getter with one output. `convert` returns `None` if the value is not of a type
/// that a property for which `reads` returns true can have.
fn get<T>(
    data: Option<&FactsData>,
    (row, property): (FactsRow, FactsPropertyId),
    value: Option<&mut MaybeUninit<T>>,
    present: Option<&mut MaybeUninit<bool>>,
    (reads, wrong_type): (impl FnOnce(&Property) -> bool, &'static str),
    convert: impl FnOnce(&Cell<'_>) -> Option<T>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let data = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        let value = value.ok_or_else(|| Failure::invalid_argument("`value` is NULL"))?;
        let present = present.ok_or_else(|| Failure::invalid_argument("`present` is NULL"))?;
        data.require_open()?;
        guard::call_engine(&data.engine, || {
            let cell = data.cell(row, property, reads, wrong_type)?;
            if let Some(cell) = &cell {
                value.write(convert(cell).ok_or_else(unexpected_value)?);
            }
            present.write(cell.is_some());
            Ok(())
        })
    })
}

fn unexpected_value() -> Failure {
    Failure::internal("a cell has a value of another type than its property".to_owned())
}

/// @brief Returns the number of rows in a row set of `data`.
/// @param data Result data returned by a query.
/// @param row_set Number of the row set, see `FactsData`.
/// @param[out] count Receives the row count.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL or `row_set` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_row_count(
    data: Option<&FactsData>,
    row_set: u32,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let data = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        let count = count.ok_or_else(|| Failure::invalid_argument("`count` is NULL"))?;
        data.require_open()?;
        guard::call_engine(&data.engine, || {
            let rows = u32::try_from(data.require_row_set(row_set)?.facts.len())
                .map_err(|err| Failure::internal(format!("row count exceeds u32: {err}")))?;
            count.write(rows);
            Ok(())
        })
    })
}

/// @brief Returns the number of row sets of `data`.
/// @param data Result data returned by a query or `facts_frontier_claim`.
/// @param[out] count Receives the number of row sets.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_row_set_count(
    data: Option<&FactsData>,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    get_position(data, count, "`count` is NULL", |data| {
        count_of(&data.row_sets)
    })
}

/// @brief Returns the kind of the facts of a row set of `data`.
/// @param data Result data returned by a query or `facts_frontier_claim`.
/// @param row_set Number of the row set, see `FactsData`.
/// @param[out] kind Receives the kind id.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL or `row_set` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_row_set_kind(
    data: Option<&FactsData>,
    row_set: u32,
    kind: Option<&mut MaybeUninit<FactsKindId>>,
) -> FactsErrorCode {
    get_position(data, kind, "`kind` is NULL", |data| {
        Ok(data.require_row_set(row_set)?.kind.into())
    })
}

/// Does the work of a getter that is not about a value.
pub(crate) fn get_position<T>(
    data: Option<&FactsData>,
    value: Option<&mut MaybeUninit<T>>,
    null_message: &'static str,
    read: impl FnOnce(&FactsData) -> Result<T, Failure>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let data = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        read_data(data, value, null_message, read)
    })
}

/// Writes what `read` returns to `value`, unless the engine of `data` was closed.
pub(crate) fn read_data<T>(
    data: &FactsData,
    value: Option<&mut MaybeUninit<T>>,
    null_message: &'static str,
    read: impl FnOnce(&FactsData) -> Result<T, Failure>,
) -> Result<(), Failure> {
    let value = value.ok_or_else(|| Failure::invalid_argument(null_message))?;
    data.require_open()?;
    guard::call_engine(&data.engine, || {
        value.write(read(data)?);
        Ok(())
    })
}

pub(crate) fn count_of<T>(items: &[T]) -> Result<u32, Failure> {
    u32::try_from(items.len())
        .map_err(|err| Failure::internal(format!("a count exceeds u32: {err}")))
}

/// @brief Counts the jobs of a claimed chunk. They are numbered from 0.
/// @param data Data returned by `facts_frontier_claim`.
/// @param[out] count Receives the number of jobs.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, or `data` is not of a claimed chunk.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `data` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_job_count(
    data: Option<&FactsData>,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    get_position(data, count, "`count` is NULL", |data| {
        count_of(&data.require_jobs()?.jobs)
    })
}

/// @brief Reads the attempt of a claimed job, which `facts_complete` and `facts_fail` need.
/// @param data Data returned by `facts_frontier_claim`.
/// @param job Job number.
/// @param[out] attempt Receives the id of the attempt.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, `data` is not of a claimed chunk, or
/// `job` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `data` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_job_attempt(
    data: Option<&FactsData>,
    job: u32,
    attempt: Option<&mut MaybeUninit<FactsAttemptId>>,
) -> FactsErrorCode {
    get_position(data, attempt, "`attempt` is NULL", |data| {
        Ok(data.require_job(job)?.attempt.into())
    })
}

/// @brief Counts the facts that a job reads for an input.
/// @param data Data returned by `facts_frontier_claim`.
/// @param job Job number.
/// @param input Input id.
/// @param[out] count Receives the number of facts. It is 1 for the anchor, 0 or 1 for a lookup, and
/// any number for a set lookup.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, `data` is not of a claimed chunk,
/// `job` or `input` is out of range, or `input` is of another rule.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `data` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_count(
    data: Option<&FactsData>,
    job: u32,
    input: FactsInputId,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    get_position(data, count, "`count` is NULL", |data| {
        u32::try_from(data.input_rows(job, input)?.len())
            .map_err(|err| Failure::internal(format!("a job reads too many facts: {err}")))
    })
}

/// @brief Finds a fact that a job reads for an input, to read its values with the other getters.
/// @param data Data returned by `facts_frontier_claim`.
/// @param job Job number.
/// @param input Input id.
/// @param index Which of the facts of `facts_input_count`. Those of a set lookup are in an arbitrary
/// order, unless `FactsOpenOptions.shuffle_seed` is set.
/// @param[out] row Receives where the fact is.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, `data` is not of a claimed chunk,
/// `job`, `input` or `index` is out of range, or `input` is of another rule.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `data` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_row(
    data: Option<&FactsData>,
    job: u32,
    input: FactsInputId,
    index: u32,
    row: Option<&mut MaybeUninit<FactsRow>>,
) -> FactsErrorCode {
    get_position(data, row, "`row` is NULL", |data| {
        let rows = data.input_rows(job, input)?;
        let row = usize::try_from(index)
            .ok()
            .and_then(|index| rows.get(index).copied())
            .ok_or_else(|| Failure::invalid_argument("`index` is out of range"))?;
        Ok(FactsRow {
            row_set: input.number,
            row,
        })
    })
}

/// @brief Reads an integer or boolean value from `data`.
/// @param data Result data returned by a query.
/// @param row Where the row is.
/// @param property Property id.
/// @param[out] value Receives the integer value, or 0 or 1 for a boolean. Left as it was if the value is missing.
/// @param[out] present Receives whether the fact has a value for the property.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row, property, or type.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_integer(
    data: Option<&FactsData>,
    row: FactsRow,
    property: FactsPropertyId,
    value: Option<&mut MaybeUninit<i64>>,
    present: Option<&mut MaybeUninit<bool>>,
) -> FactsErrorCode {
    let reads = |property: &Property| {
        matches!(
            property.property_type,
            PropertyType::Integer | PropertyType::Boolean
        )
    };
    get(
        data,
        (row, property),
        value,
        present,
        (reads, "Property is not an integer or boolean"),
        |cell| {
            if let Value::Boolean(value) = cell.value {
                return Some(i64::from(value));
            }
            if let Value::Integer(value) = cell.value {
                Some(value)
            } else {
                None
            }
        },
    )
}

/// @brief Reads a timestamp value from `data`.
/// @param data Result data returned by a query.
/// @param row Where the row is.
/// @param property Property id.
/// @param[out] value Receives the timestamp value. Left as it was if the value is missing.
/// @param[out] present Receives whether the fact has a value for the property.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row, property, or type.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_timestamp(
    data: Option<&FactsData>,
    row: FactsRow,
    property: FactsPropertyId,
    value: Option<&mut MaybeUninit<FactsTimestamp>>,
    present: Option<&mut MaybeUninit<bool>>,
) -> FactsErrorCode {
    let reads = |property: &Property| property.property_type == PropertyType::Timestamp;
    get(
        data,
        (row, property),
        value,
        present,
        (reads, "Property is not a timestamp"),
        |cell| {
            if let Value::Timestamp(value) = cell.value {
                Some(value.into())
            } else {
                None
            }
        },
    )
}

/// @brief Reads a text or bytes value from `data`. The returned slice stays valid until `data` is freed.
/// @param data Result data returned by a query.
/// @param row Where the row is.
/// @param property Property id.
/// @param[out] value Receives the text or bytes slice. Left as it was if the value is missing.
/// @param[out] present Receives whether the fact has a value for the property.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row, property, or type.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_text(
    data: Option<&FactsData>,
    row: FactsRow,
    property: FactsPropertyId,
    value: Option<&mut MaybeUninit<FactsText>>,
    present: Option<&mut MaybeUninit<bool>>,
) -> FactsErrorCode {
    let reads = |property: &Property| {
        property.keep == Keep::Value
            && matches!(
                property.property_type,
                PropertyType::Text | PropertyType::Bytes
            )
    };
    get(
        data,
        (row, property),
        value,
        present,
        (reads, "Property is not a text or bytes value"),
        |cell| {
            if let Value::Text(text) = cell.value {
                return Some(bytes_to_facts_text(text.as_bytes()));
            }
            if let Value::Bytes(bytes) = cell.value {
                Some(bytes_to_facts_text(bytes))
            } else {
                None
            }
        },
    )
}

/// @brief Reads a hash value from `data`.
/// @param data Result data returned by a query.
/// @param row Where the row is.
/// @param property Property id.
/// @param[out] value Receives the hash. Left as it was if the value is missing.
/// @param[out] present Receives whether the fact has a value for the property.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row, property, or type.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_hash(
    data: Option<&FactsData>,
    row: FactsRow,
    property: FactsPropertyId,
    value: Option<&mut MaybeUninit<FactsHash>>,
    present: Option<&mut MaybeUninit<bool>>,
) -> FactsErrorCode {
    let reads = |property: &Property| property.keep == Keep::Hash;
    get(
        data,
        (row, property),
        value,
        present,
        (reads, "Property is not a hash"),
        |cell| {
            if let Value::Hash(hash) = cell.value {
                Some(hash.into())
            } else {
                None
            }
        },
    )
}

/// @brief Reads a fingerprint value from `data`. The returned slice stays valid until `data` is freed.
/// @param data Result data returned by a query.
/// @param row Where the row is.
/// @param property Property id.
/// @param[out] value Receives the fingerprint bytes. Left as it was if the value is missing.
/// @param[out] present Receives whether the fact has a value for the property.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row, property, or type.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_fingerprint(
    data: Option<&FactsData>,
    row: FactsRow,
    property: FactsPropertyId,
    value: Option<&mut MaybeUninit<FactsText>>,
    present: Option<&mut MaybeUninit<bool>>,
) -> FactsErrorCode {
    let reads = |property: &Property| property.keep == Keep::Fingerprint;
    get(
        data,
        (row, property),
        value,
        present,
        (reads, "Property is not a fingerprint"),
        |cell| {
            let Value::Fingerprint(fingerprint) = cell.value else {
                return None;
            };
            cell.fingerprint(fingerprint).map(bytes_to_facts_text)
        },
    )
}

/// @brief Reads a file value from `data`. Its texts stay valid until `data` is freed.
/// @param data Result data returned by a query.
/// @param row Where the row is.
/// @param property Property id.
/// @param[out] value Receives the file. Left as it was if the value is missing.
/// @param[out] present Receives whether the fact has a value for the property.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row, property, or type.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_file(
    data: Option<&FactsData>,
    row: FactsRow,
    property: FactsPropertyId,
    value: Option<&mut MaybeUninit<FactsFileValue>>,
    present: Option<&mut MaybeUninit<bool>>,
) -> FactsErrorCode {
    let reads = |property: &Property| property.property_type == PropertyType::File;
    get(
        data,
        (row, property),
        value,
        present,
        (reads, "Property is not a file"),
        |cell| {
            let Value::File { origin, path, meta } = cell.value else {
                return None;
            };
            let full_path = cell.full_path(origin, path)?;
            Some(FactsFileValue::new((origin, path, meta), full_path))
        },
    )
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

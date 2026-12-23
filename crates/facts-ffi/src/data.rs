//! Reading facts returned by queries.

use std::mem::MaybeUninit;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use facts_core::{
    AttemptId, Chunk, FactBatch, Fingerprint, InputRole, Keep, KindId, Property, PropertyId,
    PropertyType, Rule, Value,
};

use crate::error::{FactsErrorCode, FactsText, Failure};
use crate::guard;
use crate::handles::{EngineHandle, FolderLookup, FolderRoots};
use crate::types::{FactsAttemptId, FactsFile, FactsHash, FactsTimestamp, bytes_to_facts_text};

/// Immutable result of a query, owned by the caller and freed with `facts_data_free`.
///
/// It can be read until its engine is closed. After that its getters fail with
/// `FACTS_ERROR_INVALID_HANDLE`, but pointers they returned earlier stay valid until it is freed.
///
/// It holds row sets, numbered from 0. All rows of a row set have the same properties, and the
/// getters find a value by row set, property and row. A page of current facts has only row set 0,
/// whose rows are the facts. The data of a claimed chunk has the facts that its jobs read:
/// `facts_input_row` tells where they are.
pub struct FactsData {
    row_sets: Vec<RowSet>,
    /// The claimed jobs, if this is the data of a chunk.
    jobs: Option<Vec<ClaimedJob>>,
    folder_roots: FolderRoots,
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
    /// One for each input of the rule.
    inputs: Vec<InputRow>,
}

/// The fact that a job reads for an input.
#[derive(Clone, Copy)]
struct InputRow {
    row_set: u32,
    row: u32,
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

/// Where a value is in a [`FactsData`].
#[derive(Clone, Copy)]
struct Place {
    row_set: u32,
    property: u32,
    row: u32,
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
        facts: FactBatch,
        kind: KindId,
        folder_roots: FolderRoots,
        engine: Arc<EngineHandle>,
    ) -> Result<Self, Failure> {
        Ok(Self {
            row_sets: vec![RowSet::new(Arc::new(facts), kind)?],
            jobs: None,
            folder_roots,
            engine,
        })
    }

    /// `rule` is the one whose jobs `chunk` has.
    pub(crate) fn from_chunk(
        chunk: &Chunk,
        rule: &Rule,
        folder_roots: FolderRoots,
        engine: Arc<EngineHandle>,
    ) -> Result<Self, Failure> {
        // Row `i` of row set `j` is what job `i` reads for input `j`.
        let row_sets = rule
            .inputs
            .iter()
            .map(|input| match input.role {
                InputRole::Anchor => RowSet::new(Arc::clone(chunk.anchors()), input.kind),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let jobs = (0..)
            .zip(chunk.jobs())
            .map(|(row, job)| ClaimedJob {
                attempt: job.attempt,
                inputs: (0..)
                    .zip(&row_sets)
                    .map(|(row_set, _)| InputRow { row_set, row })
                    .collect(),
            })
            .collect();
        Ok(Self {
            row_sets,
            jobs: Some(jobs),
            folder_roots,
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

    fn require_jobs(&self) -> Result<&[ClaimedJob], Failure> {
        self.require_open()?;
        self.jobs
            .as_deref()
            .ok_or_else(|| Failure::invalid_argument("`data` is not of a claimed chunk"))
    }

    fn require_job(&self, job: u32) -> Result<&ClaimedJob, Failure> {
        let jobs = self.require_jobs()?;
        usize::try_from(job)
            .ok()
            .and_then(|index| jobs.get(index))
            .ok_or_else(|| Failure::invalid_argument("`job` is out of range"))
    }

    fn require_input(&self, job: u32, input: u32) -> Result<InputRow, Failure> {
        let inputs = &self.require_job(job)?.inputs;
        usize::try_from(input)
            .ok()
            .and_then(|index| inputs.get(index).copied())
            .ok_or_else(|| Failure::invalid_argument("`input` is out of range"))
    }

    /// Returns `None` if the value is missing. Fails if the getter does not read such properties.
    fn cell(
        &self,
        place: Place,
        reads: impl FnOnce(&Property) -> bool,
        wrong_type: &'static str,
    ) -> Result<Option<Cell<'_>>, Failure> {
        let row_set = self.require_row_set(place.row_set)?;
        let id = PropertyId(place.property);
        let property = row_set
            .property(id)
            .ok_or_else(|| Failure::invalid_argument("`property` is out of range"))?;
        let row = usize::try_from(place.row).unwrap_or(usize::MAX);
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

    fn full_path(&self, folder: Option<&str>, path: &str) -> String {
        match folder.map(|name| self.folder_roots.find(name)) {
            Some(FolderLookup::Configured(root)) => {
                Path::new(root).join(path).to_string_lossy().into_owned()
            }
            Some(FolderLookup::Undeclared | FolderLookup::Unconfigured) | None => String::new(),
        }
    }
}

impl<'a> Cell<'a> {
    fn full_path(&self, folder: Option<&str>, path: &str) -> Option<&'a str> {
        match self.row_set.derived.get(self.property.index())? {
            Derived::FullPaths(cells) => Some(
                cells
                    .get(self.row)?
                    .get_or_init(|| self.data.full_path(folder, path)),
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
    place: Place,
    value: Option<&mut MaybeUninit<T>>,
    present: Option<&mut MaybeUninit<u32>>,
    (reads, wrong_type): (impl FnOnce(&Property) -> bool, &'static str),
    convert: impl FnOnce(&Cell<'_>) -> Option<T>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let data = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        let value = value.ok_or_else(|| Failure::invalid_argument("`value` is NULL"))?;
        let present = present.ok_or_else(|| Failure::invalid_argument("`present` is NULL"))?;
        data.require_open()?;
        guard::call_engine(&data.engine, || {
            let cell = data.cell(place, reads, wrong_type)?;
            if let Some(cell) = &cell {
                value.write(convert(cell).ok_or_else(unexpected_value)?);
            }
            present.write(u32::from(cell.is_some()));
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

/// Does the work of a getter that is not about a value.
fn get_position<T>(
    data: Option<&FactsData>,
    value: Option<&mut MaybeUninit<T>>,
    null_message: &'static str,
    read: impl FnOnce(&FactsData) -> Result<T, Failure>,
) -> FactsErrorCode {
    guard::call_code(|| {
        let data = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        let value = value.ok_or_else(|| Failure::invalid_argument(null_message))?;
        data.require_open()?;
        guard::call_engine(&data.engine, || {
            value.write(read(data)?);
            Ok(())
        })
    })
}

fn count_of<T>(items: &[T]) -> Result<u32, Failure> {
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
        count_of(data.require_jobs()?)
    })
}

/// @brief Reads the attempt of a claimed job, which `facts_complete` and `facts_fail` need.
/// @param data Data returned by `facts_frontier_claim`.
/// @param job Job number.
/// @param[out] attempt Receives the id of the attempt.
/// @param[out] folder Receives the folder where the job can write files. Empty until the engine
/// supports such files.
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
    folder: Option<&mut MaybeUninit<FactsText>>,
) -> FactsErrorCode {
    get_position(data, attempt, "`attempt` is NULL", |data| {
        let folder = folder.ok_or_else(|| Failure::invalid_argument("`folder` is NULL"))?;
        let attempt = data.require_job(job)?.attempt;
        folder.write(bytes_to_facts_text(&[]));
        Ok(attempt.into())
    })
}

/// @brief Counts the facts that a job reads for an input.
/// @param data Data returned by `facts_frontier_claim`.
/// @param job Job number.
/// @param input Input number.
/// @param[out] count Receives the number of facts. It is 1 for the anchor.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, `data` is not of a claimed chunk, or
/// `job` or `input` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `data` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_count(
    data: Option<&FactsData>,
    job: u32,
    input: u32,
    count: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    get_position(data, count, "`count` is NULL", |data| {
        data.require_input(job, input).map(|_| 1)
    })
}

/// @brief Finds a fact that a job reads for an input, to read its values with the other getters.
/// @param data Data returned by `facts_frontier_claim`.
/// @param job Job number.
/// @param input Input number.
/// @param index Which of the facts of `facts_input_count`.
/// @param[out] row_set Receives the row set number.
/// @param[out] row Receives the row number.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL, `data` is not of a claimed chunk, or
/// `job`, `input` or `index` is out of range.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine of `data` was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_input_row(
    data: Option<&FactsData>,
    job: u32,
    input: u32,
    index: u32,
    row_set: Option<&mut MaybeUninit<u32>>,
    row: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    get_position(data, row_set, "`row_set` is NULL", |data| {
        let row = row.ok_or_else(|| Failure::invalid_argument("`row` is NULL"))?;
        let found = data.require_input(job, input)?;
        if index != 0 {
            return Err(Failure::invalid_argument("`index` is out of range"));
        }
        row.write(found.row);
        Ok(found.row_set)
    })
}

/// @brief Reads an integer or boolean value from `data`.
/// @param data Result data returned by a query.
/// @param row_set Number of the row set, see `FactsData`.
/// @param property Property number.
/// @param row Row index.
/// @param[out] value Receives the integer value, or 0 or 1 for a boolean. Left as it was if the value is missing.
/// @param[out] present Receives 1 if present, 0 if missing.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row set, property, row, or type.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_integer(
    data: Option<&FactsData>,
    row_set: u32,
    property: u32,
    row: u32,
    value: Option<&mut MaybeUninit<i64>>,
    present: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    let place = Place {
        row_set,
        property,
        row,
    };
    let reads = |property: &Property| {
        matches!(
            property.property_type,
            PropertyType::Integer | PropertyType::Boolean
        )
    };
    get(
        data,
        place,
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
/// @param row_set Number of the row set, see `FactsData`.
/// @param property Property number.
/// @param row Row index.
/// @param[out] value Receives the timestamp value. Left as it was if the value is missing.
/// @param[out] present Receives 1 if present, 0 if missing.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row set, property, row, or type.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_timestamp(
    data: Option<&FactsData>,
    row_set: u32,
    property: u32,
    row: u32,
    value: Option<&mut MaybeUninit<FactsTimestamp>>,
    present: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    let place = Place {
        row_set,
        property,
        row,
    };
    let reads = |property: &Property| property.property_type == PropertyType::Timestamp;
    get(
        data,
        place,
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
/// @param row_set Number of the row set, see `FactsData`.
/// @param property Property number.
/// @param row Row index.
/// @param[out] value Receives the text or bytes slice. Left as it was if the value is missing.
/// @param[out] present Receives 1 if present, 0 if missing.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row set, property, row, or type.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_text(
    data: Option<&FactsData>,
    row_set: u32,
    property: u32,
    row: u32,
    value: Option<&mut MaybeUninit<FactsText>>,
    present: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    let place = Place {
        row_set,
        property,
        row,
    };
    let reads = |property: &Property| {
        property.keep == Keep::Value
            && matches!(
                property.property_type,
                PropertyType::Text | PropertyType::Bytes
            )
    };
    get(
        data,
        place,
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
/// @param row_set Number of the row set, see `FactsData`.
/// @param property Property number.
/// @param row Row index.
/// @param[out] value Receives the hash. Left as it was if the value is missing.
/// @param[out] present Receives 1 if present, 0 if missing.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row set, property, row, or type.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_hash(
    data: Option<&FactsData>,
    row_set: u32,
    property: u32,
    row: u32,
    value: Option<&mut MaybeUninit<FactsHash>>,
    present: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    let place = Place {
        row_set,
        property,
        row,
    };
    let reads = |property: &Property| property.keep == Keep::Hash;
    get(
        data,
        place,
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
/// @param row_set Number of the row set, see `FactsData`.
/// @param property Property number.
/// @param row Row index.
/// @param[out] value Receives the fingerprint bytes. Left as it was if the value is missing.
/// @param[out] present Receives 1 if present, 0 if missing.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row set, property, row, or type.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_fingerprint(
    data: Option<&FactsData>,
    row_set: u32,
    property: u32,
    row: u32,
    value: Option<&mut MaybeUninit<FactsText>>,
    present: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    let place = Place {
        row_set,
        property,
        row,
    };
    let reads = |property: &Property| property.keep == Keep::Fingerprint;
    get(
        data,
        place,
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

/// @brief Reads a file value from `data`. Returned text slices stay valid until `data` is freed.
///
/// If the value is missing, only `present` is set, and the other outputs are left as they were.
///
/// @param data Result data returned by a query.
/// @param row_set Number of the row set, see `FactsData`.
/// @param property Property number.
/// @param row Row index.
/// @param[out] folder Receives the input folder name, or empty for a job-written file.
/// @param[out] path Receives the relative path within the folder.
/// @param[out] full_path Receives the resolved path on disk, or empty if unconfigured.
/// @param[out] file Receives the file size, modification time, and hash.
/// @param[out] present Receives 1 if present, 0 if missing.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT Invalid pointer, row set, property, row, or type.
/// @retval FACTS_ERROR_INVALID_HANDLE The engine that `data` came from was closed.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_get_file(
    data: Option<&FactsData>,
    row_set: u32,
    property: u32,
    row: u32,
    folder: Option<&mut MaybeUninit<FactsText>>,
    path: Option<&mut MaybeUninit<FactsText>>,
    full_path: Option<&mut MaybeUninit<FactsText>>,
    file: Option<&mut MaybeUninit<FactsFile>>,
    present: Option<&mut MaybeUninit<u32>>,
) -> FactsErrorCode {
    let place = Place {
        row_set,
        property,
        row,
    };
    guard::call_code(|| {
        let data = data.ok_or_else(|| Failure::invalid_argument("`data` is NULL"))?;
        let folder_out = folder.ok_or_else(|| Failure::invalid_argument("`folder` is NULL"))?;
        let path_out = path.ok_or_else(|| Failure::invalid_argument("`path` is NULL"))?;
        let full_path_out =
            full_path.ok_or_else(|| Failure::invalid_argument("`full_path` is NULL"))?;
        let file_out = file.ok_or_else(|| Failure::invalid_argument("`file` is NULL"))?;
        let present = present.ok_or_else(|| Failure::invalid_argument("`present` is NULL"))?;
        data.require_open()?;
        guard::call_engine(&data.engine, || {
            let reads = |property: &Property| property.property_type == PropertyType::File;
            let cell = data.cell(place, reads, "Property is not a file")?;
            if let Some(cell) = &cell {
                let Value::File { folder, path, meta } = cell.value else {
                    return Err(unexpected_value());
                };
                let full_path = cell.full_path(folder, path).ok_or_else(unexpected_value)?;
                folder_out.write(bytes_to_facts_text(folder.unwrap_or("").as_bytes()));
                path_out.write(bytes_to_facts_text(path.as_bytes()));
                full_path_out.write(bytes_to_facts_text(full_path.as_bytes()));
                file_out.write(meta.into());
            }
            present.write(u32::from(cell.is_some()));
            Ok(())
        })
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

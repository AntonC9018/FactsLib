//! Generational handles and internal handle tables.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use facts_core::{Engine, FactId, Filter, Hasher, KindId, PartitionId};
use facts_sqlite::SqliteDatabase;

use crate::error::Failure;

/// Handle to an open engine. `id == 0` is never valid.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsEngine {
    pub id: u64,
}

/// Handle to an open partition. `id == 0` is never valid.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsPartition {
    pub id: u64,
}

/// Handle to an open query cursor. `id == 0` is never valid.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsQuery {
    pub id: u64,
}

/// Handle to a streaming hasher. `id == 0` is never valid.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsHasher {
    pub id: u64,
}

/// Handle to a cancellation token. `id == 0` means the operation cannot be cancelled.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsCancel {
    pub id: u64,
}

#[derive(Debug)]
struct Slot<T> {
    generation: u32,
    value: Option<T>,
}

/// Stores values behind generational 64-bit ids where 0 is never valid.
#[derive(Debug)]
pub(crate) struct HandleTable<T> {
    slots: Vec<Slot<T>>,
    free_list: Vec<u32>,
}

impl<T> HandleTable<T> {
    pub(crate) const fn new() -> Self {
        Self {
            slots: Vec::new(),
            free_list: Vec::new(),
        }
    }

    pub(crate) fn insert(&mut self, value: T) -> Result<u64, Failure> {
        if let Some(index) = self.free_list.pop() {
            let slot_idx = usize::try_from(index)
                .map_err(|err| Failure::internal(format!("handle index overflow: {err}")))?;
            let slot = self
                .slots
                .get_mut(slot_idx)
                .ok_or_else(|| Failure::internal("free handle slot missing".to_owned()))?;
            slot.value = Some(value);
            return Ok(pack_id(slot.generation, index));
        }

        let index = u32::try_from(self.slots.len())
            .map_err(|err| Failure::internal(format!("too many open handles: {err}")))?;
        let generation = 1;
        self.slots.push(Slot {
            generation,
            value: Some(value),
        });
        Ok(pack_id(generation, index))
    }

    pub(crate) fn get(&self, id: u64) -> Option<T>
    where
        T: Clone,
    {
        let (generation, index) = unpack_id(id)?;
        let slot = self.slots.get(usize::try_from(index).ok()?)?;
        if slot.generation != generation {
            return None;
        }
        slot.value.clone()
    }

    pub(crate) fn remove(&mut self, id: u64) -> Option<T> {
        let (generation, index) = unpack_id(id)?;
        let slot = self.slots.get_mut(usize::try_from(index).ok()?)?;
        if slot.generation != generation {
            return None;
        }
        let value = slot.value.take()?;
        let next = slot.generation.wrapping_add(1);
        slot.generation = if next == 0 { 1 } else { next };
        self.free_list.push(index);
        Some(value)
    }
}

fn pack_id(generation: u32, index: u32) -> u64 {
    (u64::from(generation) << 32) | u64::from(index)
}

fn unpack_id(id: u64) -> Option<(u32, u32)> {
    if id == 0 {
        return None;
    }
    let generation = u32::try_from(id >> 32).ok()?;
    if generation == 0 {
        return None;
    }
    let index = u32::try_from(id & u64::from(u32::MAX)).ok()?;
    Some((generation, index))
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, Failure> {
    match mutex.lock() {
        Ok(guard) => Ok(guard),
        Err(err) => Err(Failure::internal(format!(
            "internal lock was poisoned: {err}"
        ))),
    }
}

#[derive(Debug)]
pub(crate) struct EngineState {
    pub(crate) open: bool,
    pub(crate) engine: Engine<SqliteDatabase>,
    #[expect(dead_code, reason = "stored for later run/frontier shuffling steps")]
    pub(crate) shuffle_seed: u64,
    pub(crate) child_partitions: Vec<u64>,
    pub(crate) child_queries: Vec<(u64, u64)>,
}

#[derive(Debug)]
pub(crate) struct EngineHandle {
    pub(crate) state: Mutex<EngineState>,
}

#[derive(Debug)]
pub(crate) struct PartitionHandle {
    pub(crate) engine: Arc<EngineHandle>,
    pub(crate) partition_id: PartitionId,
    pub(crate) folder_roots: Vec<(String, Option<String>)>,
    pub(crate) open: AtomicBool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum FolderLookup<'a> {
    Undeclared,
    Unconfigured,
    Configured(&'a str),
}

impl PartitionHandle {
    pub(crate) fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }

    pub(crate) fn find_folder(&self, name: &str) -> FolderLookup<'_> {
        let Some((_, root)) = self
            .folder_roots
            .iter()
            .find(|(folder_name, _)| folder_name == name)
        else {
            return FolderLookup::Undeclared;
        };
        match root.as_deref() {
            Some(path) => FolderLookup::Configured(path),
            None => FolderLookup::Unconfigured,
        }
    }
}

#[derive(Debug)]
pub(crate) struct QueryState {
    pub(crate) next_after: Option<FactId>,
    pub(crate) done: bool,
}

#[derive(Debug)]
pub(crate) struct QueryHandle {
    pub(crate) partition: Arc<PartitionHandle>,
    pub(crate) kind: KindId,
    pub(crate) filter: Option<Filter>,
    pub(crate) state: Mutex<QueryState>,
}

#[derive(Debug)]
pub(crate) struct HasherHandle {
    pub(crate) state: Mutex<Option<Hasher>>,
}

#[derive(Debug)]
pub(crate) struct CancelHandle {
    pub(crate) flag: Arc<AtomicBool>,
}

pub(crate) static ENGINES: Mutex<HandleTable<Arc<EngineHandle>>> = Mutex::new(HandleTable::new());
pub(crate) static PARTITIONS: Mutex<HandleTable<Arc<PartitionHandle>>> =
    Mutex::new(HandleTable::new());
pub(crate) static QUERIES: Mutex<HandleTable<Arc<QueryHandle>>> = Mutex::new(HandleTable::new());
pub(crate) static HASHERS: Mutex<HandleTable<Arc<HasherHandle>>> = Mutex::new(HandleTable::new());
pub(crate) static CANCELS: Mutex<HandleTable<Arc<CancelHandle>>> = Mutex::new(HandleTable::new());

pub(crate) fn get_engine(handle: FactsEngine) -> Result<Arc<EngineHandle>, Failure> {
    lock(&ENGINES)?
        .get(handle.id)
        .ok_or_else(|| Failure::invalid_handle("Invalid or closed engine handle"))
}

pub(crate) fn get_partition(handle: FactsPartition) -> Result<Arc<PartitionHandle>, Failure> {
    let partition = lock(&PARTITIONS)?
        .get(handle.id)
        .ok_or_else(|| Failure::invalid_handle("Invalid or closed partition handle"))?;
    if !partition.is_open() {
        return Err(Failure::invalid_handle(
            "Invalid or closed partition handle",
        ));
    }
    Ok(partition)
}

pub(crate) fn get_query(handle: FactsQuery) -> Result<Arc<QueryHandle>, Failure> {
    let query = lock(&QUERIES)?
        .get(handle.id)
        .ok_or_else(|| Failure::invalid_handle("Invalid or closed query handle"))?;
    if !query.partition.is_open() {
        return Err(Failure::invalid_handle("Invalid or closed query handle"));
    }
    Ok(query)
}

pub(crate) fn get_hasher(handle: FactsHasher) -> Result<Arc<HasherHandle>, Failure> {
    lock(&HASHERS)?
        .get(handle.id)
        .ok_or_else(|| Failure::invalid_handle("Invalid or closed hasher handle"))
}

/// Returns the shared cancellation flag for `handle`, or `None` when `handle.id == 0`.
pub(crate) fn get_cancel_flag(handle: FactsCancel) -> Result<Option<Arc<AtomicBool>>, Failure> {
    if handle.id == 0 {
        return Ok(None);
    }
    let cancel = lock(&CANCELS)?
        .get(handle.id)
        .ok_or_else(|| Failure::invalid_handle("Invalid or closed cancel handle"))?;
    Ok(Some(Arc::clone(&cancel.flag)))
}

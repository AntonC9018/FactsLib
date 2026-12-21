//! Generational handles and internal handle tables.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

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

pub(crate) fn lock_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug)]
struct GateState {
    closing: bool,
    active: usize,
}

/// Tracks active calls on a handle so closing rejects new calls and waits for in-flight ones.
#[derive(Debug)]
pub(crate) struct ActiveGate {
    state: Mutex<GateState>,
    idle: Condvar,
}

impl ActiveGate {
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(GateState {
                closing: false,
                active: 0,
            }),
            idle: Condvar::new(),
        }
    }

    pub(crate) fn is_closing(&self) -> Result<bool, Failure> {
        Ok(lock(&self.state)?.closing)
    }

    pub(crate) fn is_closing_recover(&self) -> bool {
        lock_recover(&self.state).closing
    }

    pub(crate) fn enter(&self, closed_message: &'static str) -> Result<ActiveGuard<'_>, Failure> {
        let mut state = lock(&self.state)?;
        if state.closing {
            return Err(Failure::invalid_handle(closed_message));
        }
        state.active = state
            .active
            .checked_add(1)
            .ok_or_else(|| Failure::internal("active handle count overflow".to_owned()))?;
        Ok(ActiveGuard { gate: self })
    }

    /// Marks the gate as closing and returns `true` if this call transitioned `false -> true`.
    pub(crate) fn begin_close_recover(&self) -> bool {
        let mut state = lock_recover(&self.state);
        let transitioned = !state.closing;
        state.closing = true;
        transitioned
    }

    /// Marks the gate as closing and returns `true` if this call transitioned `false -> true`.
    pub(crate) fn begin_close(&self) -> Result<bool, Failure> {
        let mut state = lock(&self.state)?;
        let transitioned = !state.closing;
        state.closing = true;
        Ok(transitioned)
    }

    /// Waits until all active guards on this gate have been dropped, recovering poisoned locks.
    pub(crate) fn wait_idle_recover(&self) {
        let mut state = lock_recover(&self.state);
        while state.active > 0 {
            state = self
                .idle
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Waits until all active guards on this gate have been dropped.
    pub(crate) fn wait_idle(&self) -> Result<(), Failure> {
        let mut state = lock(&self.state)?;
        while state.active > 0 {
            state = match self.idle.wait(state) {
                Ok(guard) => guard,
                Err(err) => {
                    return Err(Failure::internal(format!(
                        "internal lock was poisoned: {err}"
                    )));
                }
            };
        }
        Ok(())
    }
}

/// Releases one active slot on an [`ActiveGate`] when dropped.
#[derive(Debug)]
pub(crate) struct ActiveGuard<'a> {
    gate: &'a ActiveGate,
}

impl Drop for ActiveGuard<'_> {
    fn drop(&mut self) {
        let mut state = lock_recover(&self.gate.state);
        state.active = state.active.saturating_sub(1);
        if state.active == 0 {
            self.gate.idle.notify_all();
        }
    }
}

#[derive(Debug)]
pub(crate) struct EngineState {
    pub(crate) open: bool,
    pub(crate) engine: Option<Engine<SqliteDatabase>>,
    #[expect(dead_code, reason = "stored for later run/frontier shuffling steps")]
    pub(crate) shuffle_seed: u64,
    pub(crate) child_partitions: Vec<(u64, Arc<PartitionHandle>)>,
    pub(crate) child_queries: Vec<(u64, u64, Arc<QueryHandle>)>,
}

impl EngineState {
    pub(crate) fn engine(&self) -> Result<&Engine<SqliteDatabase>, Failure> {
        if !self.open {
            return Err(Failure::invalid_handle("Invalid or closed engine handle"));
        }
        self.engine
            .as_ref()
            .ok_or_else(|| Failure::invalid_handle("Invalid or closed engine handle"))
    }

    pub(crate) fn engine_mut(&mut self) -> Result<&mut Engine<SqliteDatabase>, Failure> {
        if !self.open {
            return Err(Failure::invalid_handle("Invalid or closed engine handle"));
        }
        self.engine
            .as_mut()
            .ok_or_else(|| Failure::invalid_handle("Invalid or closed engine handle"))
    }
}

#[derive(Debug)]
pub(crate) struct EngineHandle {
    pub(crate) poisoned: AtomicBool,
    pub(crate) gate: ActiveGate,
    pub(crate) state: Mutex<EngineState>,
}

impl EngineHandle {
    pub(crate) fn check_not_poisoned(&self) -> Result<(), Failure> {
        if self.poisoned.load(Ordering::Acquire) {
            return Err(Failure::internal(
                "Engine handle was poisoned by a previous panic".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(crate) struct PartitionHandle {
    pub(crate) engine: Arc<EngineHandle>,
    pub(crate) partition_id: PartitionId,
    pub(crate) folder_roots: Vec<(String, Option<String>)>,
    pub(crate) gate: ActiveGate,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum FolderLookup<'a> {
    Undeclared,
    Unconfigured,
    Configured(&'a str),
}

impl PartitionHandle {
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
    pub(crate) gate: ActiveGate,
    pub(crate) state: Mutex<QueryState>,
}

#[derive(Debug)]
pub(crate) struct HasherHandle {
    pub(crate) gate: ActiveGate,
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
    let engine = lock(&ENGINES)?
        .get(handle.id)
        .ok_or_else(|| Failure::invalid_handle("Invalid or closed engine handle"))?;
    engine.check_not_poisoned()?;
    Ok(engine)
}

pub(crate) fn get_partition(handle: FactsPartition) -> Result<Arc<PartitionHandle>, Failure> {
    let partition = lock(&PARTITIONS)?
        .get(handle.id)
        .ok_or_else(|| Failure::invalid_handle("Invalid or closed partition handle"))?;
    partition.engine.check_not_poisoned()?;
    if partition.gate.is_closing()? || partition.engine.gate.is_closing()? {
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
    query.partition.engine.check_not_poisoned()?;
    if query.gate.is_closing()?
        || query.partition.gate.is_closing()?
        || query.partition.engine.gate.is_closing()?
    {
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

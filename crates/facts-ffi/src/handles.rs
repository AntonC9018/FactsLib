//! Generational handles and internal handle tables.

use std::collections::BTreeSet;
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

use facts_core::{
    Chunk, Engine, FactId, FileCheck, FileHashing, FilesFolder, Filter, Frontier, Hasher,
    InputFolders, KindId, PartitionId, RunId, Schema,
};
use facts_core::{OutputFolders, PartitionFolders};
use facts_sqlite::SqliteDatabase;

use crate::error::{FactsErrorCode, Failure};
use crate::guard;

pub(crate) const CLOSED_ENGINE: &str = "Invalid or closed engine handle";
pub(crate) const CLOSED_PARTITION: &str = "Invalid or closed partition handle";
pub(crate) const CLOSED_QUERY: &str = "Invalid or closed query handle";
pub(crate) const CLOSED_RUN: &str = "Invalid or closed run handle";
pub(crate) const CLOSED_FRONTIER: &str = "Invalid or closed frontier handle";
pub(crate) const CLOSED_CHUNK: &str = "Invalid or ended chunk handle";
pub(crate) const CLOSED_HASHER: &str = "Invalid or closed hasher handle";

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

/// Handle to an open run. `id == 0` is never valid.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsRun {
    pub id: u64,
}

/// Handle to the jobs of a rule that must run. `id == 0` is never valid.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsFrontier {
    pub id: u64,
}

/// Handle to claimed jobs. `id == 0` is never valid.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsChunk {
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

/// For calls that the host cannot cancel. They still stop when something they use is closed.
pub(crate) const NO_CANCEL: FactsCancel = FactsCancel { id: 0 };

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

/// One C call while it runs.
#[derive(Debug)]
pub(crate) struct Call {
    name: &'static str,
    /// Set when the host cancels the call, or closes something that it uses.
    stopped: Arc<AtomicBool>,
}

impl Call {
    pub(crate) fn new(name: &'static str) -> Arc<Self> {
        Arc::new(Self {
            name,
            stopped: Arc::new(AtomicBool::new(false)),
        })
    }

    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }
}

/// Knows the calls that use something, so that closing it can refuse new calls, and stop and wait for
/// the running ones.
#[derive(Debug)]
pub(crate) struct Gate {
    /// Only set while `running` is locked, so no call can enter once closing has begun.
    closed: AtomicBool,
    running: Mutex<Vec<Arc<Call>>>,
    idle: Condvar,
}

impl Gate {
    pub(crate) const fn new() -> Self {
        Self {
            closed: AtomicBool::new(false),
            running: Mutex::new(Vec::new()),
            idle: Condvar::new(),
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    fn try_enter(&self, call: &Arc<Call>) -> bool {
        let mut running = lock_recover(&self.running);
        if self.is_closed() {
            return false;
        }
        running.push(Arc::clone(call));
        true
    }

    fn leave(&self, call: &Arc<Call>) -> bool {
        let mut running = lock_recover(&self.running);
        if let Some(index) = running.iter().position(|entry| Arc::ptr_eq(entry, call)) {
            running.swap_remove(index);
        }
        running.is_empty()
    }

    /// Lets `call` in until the pass is dropped. Returns `None` if the gate is closed.
    pub(crate) fn enter(&self, call: &Arc<Call>) -> Option<Pass<'_>> {
        self.try_enter(call).then(|| Pass {
            gate: self,
            call: Arc::clone(call),
        })
    }

    /// Refuses new calls and tells the running ones to stop, without waiting for them. Returns `None`
    /// if the gate was closed before.
    pub(crate) fn close(&self) -> Option<StoppedCalls> {
        let running = lock_recover(&self.running);
        if self.closed.swap(true, Ordering::AcqRel) {
            return None;
        }
        for call in running.iter() {
            call.stop();
        }
        Some(StoppedCalls(running.iter().map(|call| call.name).collect()))
    }

    #[cfg(test)]
    pub(crate) fn is_running(&self, name: &str) -> bool {
        let running = lock_recover(&self.running);
        running.iter().any(|call| call.name == name)
    }

    pub(crate) fn wait_until_idle(&self) {
        let running = lock_recover(&self.running);
        let _running = self
            .idle
            .wait_while(running, |running| !running.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
    }
}

/// The names of the calls that were running when a gate was closed.
#[derive(Debug)]
#[must_use]
pub(crate) struct StoppedCalls(BTreeSet<&'static str>);

impl StoppedCalls {
    /// Fails if there were any, since the host closed something that it was still using.
    pub(crate) fn refuse(self, message: &'static str) -> Result<(), Failure> {
        if self.0.is_empty() {
            return Ok(());
        }
        let names: Vec<_> = self.0.into_iter().collect();
        Err(Failure::calls_running(message, names.join(", ")))
    }
}

/// Lets a call through a [`Gate`] until it is dropped.
#[derive(Debug)]
pub(crate) struct Pass<'a> {
    gate: &'a Gate,
    call: Arc<Call>,
}

impl Drop for Pass<'_> {
    fn drop(&mut self) {
        if self.gate.leave(&self.call) {
            self.gate.idle.notify_all();
        }
    }
}

/// Lets a call through several nested [`Gate`]s, the outer ones first. It leaves all of them before
/// waking any waiter, so that nothing that was closed is still seen as used by the call.
struct Passes<'a> {
    call: Arc<Call>,
    gates: Vec<&'a Gate>,
}

impl<'a> Passes<'a> {
    fn enter(gates: &[&'a Gate], call: &Arc<Call>) -> Option<Self> {
        let mut entered = Self {
            call: Arc::clone(call),
            gates: Vec::with_capacity(gates.len()),
        };
        for &gate in gates {
            if !gate.try_enter(call) {
                return None;
            }
            entered.gates.push(gate);
        }
        Some(entered)
    }
}

impl Drop for Passes<'_> {
    fn drop(&mut self) {
        self.gates.retain(|gate| gate.leave(&self.call));
        for &gate in &self.gates {
            gate.idle.notify_all();
        }
    }
}

/// Runs `body` as a call that passes `gates`, all of them things of `engine`. `body` gets the flag that
/// tells it to stop.
fn run_call<T>(
    call: &Arc<Call>,
    engine: &EngineHandle,
    gates: &[&Gate],
    closed_message: &'static str,
    cancel: FactsCancel,
    body: impl FnOnce(&Arc<AtomicBool>) -> Result<T, Failure>,
) -> Result<T, Failure> {
    // Enter gates before `call_engine` so a poisoned-then-closed engine reports `INVALID_HANDLE`.
    let _passes =
        Passes::enter(gates, call).ok_or_else(|| Failure::invalid_handle(closed_message))?;
    guard::call_engine(engine, || {
        let cancel = get_cancel(cancel)?;
        let _cancel_pass = cancel.as_ref().and_then(|cancel| cancel.attach(call));
        body(&call.stopped).map_err(|failure| {
            // A stopped call does not go on waiting for a lock, which looks as if the time was up.
            let gave_up_waiting = failure.code == FactsErrorCode::FactsErrorDatabaseBusy
                && call.stopped.load(Ordering::Acquire);
            let failure = if gave_up_waiting {
                Failure::cancelled()
            } else {
                failure
            };
            let cancelled = cancel
                .as_ref()
                .is_some_and(|cancel| cancel.gate.is_closed());
            if failure.code == FactsErrorCode::FactsErrorCancelled && !cancelled {
                failure.into_closed_during_call()
            } else {
                failure
            }
        })
    })
}

#[derive(Debug)]
pub(crate) struct EngineState {
    /// `None` once the engine is closed.
    pub(crate) engine: Option<Engine<SqliteDatabase>>,
    pub(crate) partitions: Vec<u64>,
    pub(crate) queries: Vec<PartitionChild>,
    pub(crate) runs: Vec<PartitionChild>,
}

/// Something that is open, by the ids of its handle and of its partition's.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PartitionChild {
    pub(crate) id: u64,
    pub(crate) partition: u64,
}

impl EngineState {
    pub(crate) fn engine(&self) -> Result<&Engine<SqliteDatabase>, Failure> {
        self.engine
            .as_ref()
            .ok_or_else(|| Failure::invalid_handle(CLOSED_ENGINE))
    }

    pub(crate) fn engine_mut(&mut self) -> Result<&mut Engine<SqliteDatabase>, Failure> {
        self.engine
            .as_mut()
            .ok_or_else(|| Failure::invalid_handle(CLOSED_ENGINE))
    }
}

/// The call that uses the state of an engine now, so that it can stop waiting for a lock on the
/// database.
#[derive(Debug, Default)]
pub(crate) struct CurrentCall {
    stopped: Mutex<Option<Arc<AtomicBool>>>,
}

impl CurrentCall {
    pub(crate) fn is_stopped(&self) -> bool {
        lock_recover(&self.stopped)
            .as_ref()
            .is_some_and(|stopped| stopped.load(Ordering::Acquire))
    }

    fn set(&self, stopped: Option<Arc<AtomicBool>>) {
        *lock_recover(&self.stopped) = stopped;
    }
}

/// The locked state of an engine, for one call.
#[derive(Debug)]
pub(crate) struct LockedState<'a> {
    state: MutexGuard<'a, EngineState>,
    current_call: &'a CurrentCall,
}

impl Deref for LockedState<'_> {
    type Target = EngineState;

    fn deref(&self) -> &EngineState {
        &self.state
    }
}

impl DerefMut for LockedState<'_> {
    fn deref_mut(&mut self) -> &mut EngineState {
        &mut self.state
    }
}

impl Drop for LockedState<'_> {
    fn drop(&mut self) {
        // The state is still locked, so this cannot be the next call already.
        self.current_call.set(None);
    }
}

#[derive(Debug)]
pub(crate) struct EngineHandle {
    /// Never changes, so reading it does not wait for the calls that use the state.
    pub(crate) schema: Arc<Schema>,
    pub(crate) poisoned: AtomicBool,
    pub(crate) gate: Gate,
    pub(crate) state: Mutex<EngineState>,
    /// Only set while `state` is locked.
    pub(crate) current_call: Arc<CurrentCall>,
    /// Where the files should have been, once the host asked. It does not change until they are found.
    pub(crate) missing_folder: OnceLock<String>,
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

    /// Runs `body` as the C call `name` on this engine.
    pub(crate) fn run<T>(
        &self,
        name: &'static str,
        body: impl FnOnce(&Arc<AtomicBool>) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        self.run_cancellable(name, NO_CANCEL, body)
    }

    pub(crate) fn run_cancellable<T>(
        &self,
        name: &'static str,
        cancel: FactsCancel,
        body: impl FnOnce(&Arc<AtomicBool>) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        run_call(
            &Call::new(name),
            self,
            &[&self.gate],
            CLOSED_ENGINE,
            cancel,
            body,
        )
    }

    /// Waits for the other calls that use the state, unless this call is stopped meanwhile.
    pub(crate) fn lock_state(&self, stopped: &Arc<AtomicBool>) -> Result<LockedState<'_>, Failure> {
        let state = lock(&self.state)?;
        if stopped.load(Ordering::Acquire) {
            return Err(Failure::cancelled());
        }
        self.current_call.set(Some(Arc::clone(stopped)));
        Ok(LockedState {
            state,
            current_call: &self.current_call,
        })
    }
}

#[derive(Debug)]
pub(crate) struct PartitionHandle {
    pub(crate) engine: Arc<EngineHandle>,
    pub(crate) partition_id: PartitionId,
    pub(crate) folders: Folders,
    pub(crate) gate: Gate,
}

impl PartitionHandle {
    pub(crate) fn is_closed(&self) -> bool {
        self.gate.is_closed() || self.engine.gate.is_closed()
    }

    /// Runs `body` as the C call `name` on this partition.
    pub(crate) fn run<T>(
        &self,
        name: &'static str,
        cancel: FactsCancel,
        body: impl FnOnce(&Arc<AtomicBool>) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        run_call(
            &Call::new(name),
            &self.engine,
            &[&self.engine.gate, &self.gate],
            CLOSED_PARTITION,
            cancel,
            body,
        )
    }
}

/// Where the files of a partition are.
#[derive(Debug, Clone)]
pub(crate) struct Folders {
    pub(crate) input: InputFolders,
    pub(crate) output: OutputFolders,
    pub(crate) written: Arc<FilesFolder>,
}

impl Folders {
    /// `partition` is `None` if it is new.
    pub(crate) fn of_partition(&self, partition: Option<PartitionId>) -> PartitionFolders<'_> {
        PartitionFolders {
            partition,
            input: &self.input,
            output: &self.output,
        }
    }
}

/// What a query about the facts of one kind reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FactQuery {
    Current,
    ManualEntries,
    OutdatedManualEntries,
    Collisions,
}

/// What a query reads.
#[derive(Debug)]
pub(crate) enum Queried {
    Facts {
        kind: KindId,
        filter: Option<Filter>,
        query: FactQuery,
    },
    ChangedFiles {
        hashing: FileHashing,
    },
    /// The facts that have the file at this path.
    FactsByFile(PathBuf),
}

/// How far a query is.
#[derive(Debug, Default)]
pub(crate) struct QueryState {
    pub(crate) next_after: Option<FactId>,
    /// Only used for changed files.
    pub(crate) check: FileCheck,
    pub(crate) done: bool,
}

#[derive(Debug)]
pub(crate) struct QueryHandle {
    pub(crate) partition: Arc<PartitionHandle>,
    pub(crate) reads: Queried,
    pub(crate) gate: Gate,
    pub(crate) state: Mutex<QueryState>,
}

impl QueryHandle {
    pub(crate) fn is_closed(&self) -> bool {
        self.gate.is_closed() || self.partition.is_closed()
    }

    /// Runs `body` as the C call `name` on this query.
    pub(crate) fn run<T>(
        &self,
        name: &'static str,
        cancel: FactsCancel,
        body: impl FnOnce(&Arc<AtomicBool>) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let engine = &self.partition.engine;
        run_call(
            &Call::new(name),
            engine,
            &[&engine.gate, &self.partition.gate, &self.gate],
            CLOSED_QUERY,
            cancel,
            body,
        )
    }
}

/// What a run still has open, and whether it ended.
#[derive(Debug, Default)]
pub(crate) struct RunState {
    pub(crate) finished: bool,
    pub(crate) frontiers: Vec<u64>,
    pub(crate) chunk: Option<u64>,
}

#[derive(Debug)]
pub(crate) struct RunHandle {
    pub(crate) partition: Arc<PartitionHandle>,
    pub(crate) run_id: RunId,
    pub(crate) gate: Gate,
    /// Locked after the state of the engine.
    pub(crate) state: Mutex<RunState>,
}

impl RunHandle {
    pub(crate) fn is_closed(&self) -> bool {
        self.gate.is_closed() || self.partition.is_closed()
    }

    /// Runs `body` as the C call `name` on this run.
    pub(crate) fn run<T>(
        &self,
        name: &'static str,
        cancel: FactsCancel,
        body: impl FnOnce(&Arc<AtomicBool>) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let engine = &self.partition.engine;
        run_call(
            &Call::new(name),
            engine,
            &[&engine.gate, &self.partition.gate, &self.gate],
            CLOSED_RUN,
            cancel,
            body,
        )
    }
}

#[derive(Debug)]
pub(crate) struct FrontierHandle {
    pub(crate) run: Arc<RunHandle>,
    pub(crate) gate: Gate,
    /// Where its jobs write files. `None` if the rule outputs no kind with a file.
    pub(crate) files_folder: Option<Arc<FilesFolder>>,
    /// Locked before the state of the engine.
    pub(crate) state: Mutex<Frontier>,
}

impl FrontierHandle {
    /// Runs `body` as the C call `name` on this frontier.
    pub(crate) fn run<T>(
        &self,
        name: &'static str,
        cancel: FactsCancel,
        body: impl FnOnce(&Arc<AtomicBool>) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let partition = &self.run.partition;
        run_call(
            &Call::new(name),
            &partition.engine,
            &[
                &partition.engine.gate,
                &partition.gate,
                &self.run.gate,
                &self.gate,
            ],
            CLOSED_FRONTIER,
            cancel,
            body,
        )
    }
}

#[derive(Debug)]
pub(crate) struct ChunkHandle {
    pub(crate) run: Arc<RunHandle>,
    /// As in [`FrontierHandle`].
    pub(crate) files_folder: Option<Arc<FilesFolder>>,
    /// `None` once the chunk ended. Locked before the state of the engine, so that recording results
    /// does not wait for SQLite.
    pub(crate) state: Mutex<Option<Chunk>>,
}

impl ChunkHandle {
    /// Runs `body` as the C call `name` on this chunk.
    pub(crate) fn run<T>(
        &self,
        name: &'static str,
        body: impl FnOnce(&mut Option<Chunk>, &Arc<AtomicBool>) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        self.run.run(name, NO_CANCEL, |stopped| {
            let mut state = lock(&self.state)?;
            if stopped.load(Ordering::Acquire) {
                return Err(Failure::cancelled());
            }
            body(&mut state, stopped)
        })
    }
}

#[derive(Debug)]
pub(crate) struct HasherHandle {
    pub(crate) gate: Gate,
    pub(crate) state: Mutex<Option<Hasher>>,
}

impl HasherHandle {
    /// Runs `body` as the C call `name` on this hasher.
    pub(crate) fn run<T>(
        &self,
        name: &'static str,
        body: impl FnOnce(&mut Option<Hasher>) -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let call = Call::new(name);
        let _pass = self
            .gate
            .enter(&call)
            .ok_or_else(|| Failure::invalid_handle(CLOSED_HASHER))?;
        let mut state = lock(&self.state)?;
        if call.stopped.load(Ordering::Acquire) {
            return Err(Failure::cancelled().into_closed_during_call());
        }
        body(&mut state)
    }
}

/// The host's request to stop the calls that it gave this handle to.
#[derive(Debug)]
pub(crate) struct CancelHandle {
    /// Closed once the host cancels.
    gate: Gate,
}

impl CancelHandle {
    pub(crate) const fn new() -> Self {
        Self { gate: Gate::new() }
    }

    pub(crate) fn cancel(&self) {
        // Cancelling twice, or cancelling running calls, is not a mistake.
        drop(self.gate.close());
    }

    /// Stops `call` when the host cancels, or now if it already did.
    fn attach(&self, call: &Arc<Call>) -> Option<Pass<'_>> {
        let pass = self.gate.enter(call);
        if pass.is_none() {
            call.stop();
        }
        pass
    }
}

pub(crate) static ENGINES: Mutex<HandleTable<Arc<EngineHandle>>> = Mutex::new(HandleTable::new());
pub(crate) static PARTITIONS: Mutex<HandleTable<Arc<PartitionHandle>>> =
    Mutex::new(HandleTable::new());
pub(crate) static QUERIES: Mutex<HandleTable<Arc<QueryHandle>>> = Mutex::new(HandleTable::new());
pub(crate) static RUNS: Mutex<HandleTable<Arc<RunHandle>>> = Mutex::new(HandleTable::new());
pub(crate) static FRONTIERS: Mutex<HandleTable<Arc<FrontierHandle>>> =
    Mutex::new(HandleTable::new());
pub(crate) static CHUNKS: Mutex<HandleTable<Arc<ChunkHandle>>> = Mutex::new(HandleTable::new());
pub(crate) static HASHERS: Mutex<HandleTable<Arc<HasherHandle>>> = Mutex::new(HandleTable::new());
pub(crate) static CANCELS: Mutex<HandleTable<Arc<CancelHandle>>> = Mutex::new(HandleTable::new());

pub(crate) fn get_engine(handle: FactsEngine) -> Result<Arc<EngineHandle>, Failure> {
    let engine = lock(&ENGINES)?
        .get(handle.id)
        .ok_or_else(|| Failure::invalid_handle(CLOSED_ENGINE))?;
    engine.check_not_poisoned()?;
    Ok(engine)
}

pub(crate) fn get_partition(handle: FactsPartition) -> Result<Arc<PartitionHandle>, Failure> {
    let partition = lock(&PARTITIONS)?
        .get(handle.id)
        .ok_or_else(|| Failure::invalid_handle(CLOSED_PARTITION))?;
    partition.engine.check_not_poisoned()?;
    if partition.is_closed() {
        return Err(Failure::invalid_handle(CLOSED_PARTITION));
    }
    Ok(partition)
}

pub(crate) fn get_query(handle: FactsQuery) -> Result<Arc<QueryHandle>, Failure> {
    let query = lock(&QUERIES)?
        .get(handle.id)
        .ok_or_else(|| Failure::invalid_handle(CLOSED_QUERY))?;
    query.partition.engine.check_not_poisoned()?;
    if query.is_closed() {
        return Err(Failure::invalid_handle(CLOSED_QUERY));
    }
    Ok(query)
}

pub(crate) fn get_run(handle: FactsRun) -> Result<Arc<RunHandle>, Failure> {
    let run = lock(&RUNS)?
        .get(handle.id)
        .ok_or_else(|| Failure::invalid_handle(CLOSED_RUN))?;
    run.partition.engine.check_not_poisoned()?;
    if run.is_closed() {
        return Err(Failure::invalid_handle(CLOSED_RUN));
    }
    Ok(run)
}

pub(crate) fn get_frontier(handle: FactsFrontier) -> Result<Arc<FrontierHandle>, Failure> {
    let frontier = lock(&FRONTIERS)?
        .get(handle.id)
        .ok_or_else(|| Failure::invalid_handle(CLOSED_FRONTIER))?;
    frontier.run.partition.engine.check_not_poisoned()?;
    if frontier.gate.is_closed() || frontier.run.is_closed() {
        return Err(Failure::invalid_handle(CLOSED_FRONTIER));
    }
    Ok(frontier)
}

pub(crate) fn get_chunk(handle: FactsChunk) -> Result<Arc<ChunkHandle>, Failure> {
    let chunk = lock(&CHUNKS)?
        .get(handle.id)
        .ok_or_else(|| Failure::invalid_handle(CLOSED_CHUNK))?;
    chunk.run.partition.engine.check_not_poisoned()?;
    if chunk.run.is_closed() {
        return Err(Failure::invalid_handle(CLOSED_CHUNK));
    }
    Ok(chunk)
}

pub(crate) fn get_hasher(handle: FactsHasher) -> Result<Arc<HasherHandle>, Failure> {
    lock(&HASHERS)?
        .get(handle.id)
        .ok_or_else(|| Failure::invalid_handle(CLOSED_HASHER))
}

/// Returns `None` for [`NO_CANCEL`].
fn get_cancel(handle: FactsCancel) -> Result<Option<Arc<CancelHandle>>, Failure> {
    if handle == NO_CANCEL {
        return Ok(None);
    }
    lock(&CANCELS)?
        .get(handle.id)
        .map(Some)
        .ok_or_else(|| Failure::invalid_handle("Invalid or closed cancel handle"))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use super::*;

    #[test]
    fn child_gate_does_not_become_idle_while_call_is_still_in_parent_gate() {
        let options = facts_sqlite::OpenOptions {
            path: ":memory:",
            password: "",
            vfs: None,
            mode: facts_sqlite::OpenMode::OpenOrCreate,
            busy_timeout: Duration::ZERO,
        };
        assert!(facts_sqlite_init::use_bundled().is_ok());
        let database = SqliteDatabase::open(&options).expect("opens");
        let core_engine = Engine::open(database, Arc::default(), None).expect("opens");
        let written = core_engine.written_files_folder().expect("is ready");
        let engine = Arc::new(EngineHandle {
            schema: Arc::new(Schema::default()),
            poisoned: AtomicBool::new(false),
            gate: Gate::new(),
            state: Mutex::new(EngineState {
                engine: None,
                partitions: Vec::new(),
                queries: Vec::new(),
                runs: Vec::new(),
            }),
            current_call: Arc::default(),
            missing_folder: OnceLock::new(),
        });
        let partition = PartitionHandle {
            engine: Arc::clone(&engine),
            partition_id: PartitionId(1),
            folders: Folders {
                input: InputFolders::default(),
                output: OutputFolders::default(),
                written,
            },
            gate: Gate::new(),
        };

        let partition = &partition;
        thread::scope(|scope| {
            let (entered_tx, entered_rx) = mpsc::channel();
            let running = scope.spawn(move || {
                partition.run("long_call", NO_CANCEL, |stopped| {
                    assert!(entered_tx.send(()).is_ok());
                    while !stopped.load(Ordering::Acquire) {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err::<(), _>(Failure::cancelled())
                })
            });
            assert!(entered_rx.recv_timeout(Duration::from_secs(5)).is_ok());

            // Simulate brief contention on the parent gate (e.g., another partition's call).
            let hold_engine_gate = lock_recover(&engine.gate.running);
            let stopped = partition.gate.close().expect("partition gate was open");
            assert!(stopped.refuse("running").is_err());

            // While the call cannot yet leave `engine.gate`, `partition.gate` must not become idle.
            let (idle_tx, idle_rx) = mpsc::channel();
            let waiting = scope.spawn(move || {
                partition.gate.wait_until_idle();
                assert!(idle_tx.send(()).is_ok());
            });
            let became_idle_early = idle_rx.recv_timeout(Duration::from_millis(30)).is_ok();
            drop(hold_engine_gate);
            assert!(waiting.join().is_ok());
            assert!(running.join().is_ok());
            assert!(
                !became_idle_early,
                "partition.gate became idle while the call was still inside engine.gate"
            );
        });
    }
}

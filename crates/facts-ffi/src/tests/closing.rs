//! Closing something that is still used: running calls, change sets and batches.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::*;
use crate::error::Failure;
use crate::handles::{EngineHandle, Gate, get_engine, get_hasher, get_partition, get_query, lock};

/// An engine with an empty partition, in a file so that it can be opened again.
struct Database {
    dir: PathBuf,
    path: String,
    schema: *mut FactsSchema,
    ids: FullSchemaIds,
    engine: FactsEngine,
    partition: FactsPartition,
}

impl Database {
    fn create(name: &str) -> Self {
        let dir = temp_dir(name);
        let path = dir.join("facts.db").to_string_lossy().into_owned();
        let (schema, ids) = build_full_schema();
        let (engine, _) = open_engine(&path, FactsOpenMode::FactsOpenOrCreate, as_ref(schema));
        let mut err = MaybeUninit::uninit();
        assert_eq!(
            facts_migrate(engine, Some(&mut err)),
            FactsErrorCode::FactsOk
        );
        let partition = open_partition(
            engine,
            "closing",
            &[empty_txt(), empty_txt()],
            FactsPartitionMode::FactsPartitionCreate,
        );
        Self {
            dir,
            path,
            schema,
            ids,
            engine,
            partition,
        }
    }

    fn handle(&self) -> Arc<EngineHandle> {
        get_engine(self.engine).expect("the engine is open")
    }

    /// Whether a fact was saved, seen by an engine that opens the closed database again.
    fn has_facts(&self) -> bool {
        let (engine, _) = open_engine(
            &self.path,
            FactsOpenMode::FactsOpenExisting,
            as_ref(self.schema),
        );
        let partition = open_partition(
            engine,
            "closing",
            &[empty_txt(), empty_txt()],
            FactsPartitionMode::FactsPartitionOpen,
        );
        let page = first_page(partition, self.ids.kind);
        let has_facts = !page.is_null();
        free_data(page);
        assert_eq!(close(engine).0, FactsErrorCode::FactsOk);
        has_facts
    }

    fn delete(self) {
        free_schema(self.schema);
        remove_dir_quietly(&self.dir);
    }
}

/// The code of a call, and the detail of its error.
fn outcome(
    call: impl FnOnce(Option<&mut MaybeUninit<FactsError>>) -> FactsErrorCode,
) -> (FactsErrorCode, String) {
    let mut err = MaybeUninit::uninit();
    let code = call(Some(&mut err));
    let detail = if code == FactsErrorCode::FactsOk {
        String::new()
    } else {
        read_detail(&assume_init(err))
    };
    (code, detail)
}

fn close(engine: FactsEngine) -> (FactsErrorCode, String) {
    outcome(|error| facts_close(engine, error))
}

fn calls_running(names: &str) -> (FactsErrorCode, String) {
    (FactsErrorCode::FactsErrorCallsRunning, names.to_owned())
}

fn wait_until(condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(30), "waited too long");
        thread::sleep(Duration::from_millis(1));
    }
}

/// Works like a long call that checks often whether it must stop.
fn run_until_stopped(stopped: &AtomicBool) -> Result<(), Failure> {
    wait_until(|| stopped.load(Ordering::Acquire));
    Err(Failure::cancelled())
}

/// Runs `close` once `gate` has let `running` in, and returns the outcome of `close` and the code of
/// `running`.
fn close_while_running(
    gate: &Gate,
    running: impl FnOnce() -> Result<(), Failure> + Send,
    close: impl FnOnce() -> (FactsErrorCode, String),
) -> ((FactsErrorCode, String), FactsErrorCode) {
    thread::scope(|scope| {
        let running = scope.spawn(|| running().map_err(|failure| failure.code));
        wait_until(|| gate.is_running("long_call"));
        let closed = close();
        assert!(running.is_finished() || !gate.is_running("long_call"));
        let code = running.join().expect("the call does not panic");
        (closed, code.expect_err("the call was stopped"))
    })
}

#[test]
fn closing_an_engine_stops_its_calls_and_names_them() {
    let database = Database::create("close-engine-running");
    let handle = database.handle();

    let (closed, code) = close_while_running(
        &handle.gate,
        || handle.run("long_call", run_until_stopped),
        || close(database.engine),
    );

    assert_eq!(closed, calls_running("long_call"));
    assert_eq!(code, FactsErrorCode::FactsErrorInvalidHandle);
    // It was closed anyway.
    assert_eq!(
        close(database.engine).0,
        FactsErrorCode::FactsErrorInvalidHandle
    );
    assert!(!database.has_facts());
    database.delete();
}

#[test]
fn closing_a_partition_stops_only_its_calls() {
    let database = Database::create("close-partition-running");
    let partition = get_partition(database.partition).expect("the partition is open");

    let (closed, code) = close_while_running(
        &partition.gate,
        || partition.run("long_call", NO_CANCEL, run_until_stopped),
        || outcome(|error| facts_partition_close(database.partition, error)),
    );

    assert_eq!(closed, calls_running("long_call"));
    assert_eq!(code, FactsErrorCode::FactsErrorInvalidHandle);
    assert_eq!(close(database.engine).0, FactsErrorCode::FactsOk);
    database.delete();
}

#[test]
fn closing_a_query_or_its_partition_stops_the_calls_on_the_query() {
    let database = Database::create("close-query-running");
    let mut err = MaybeUninit::uninit();
    let mut open_query = || {
        let mut query = MaybeUninit::uninit();
        assert_eq!(
            facts_query_current(
                database.partition,
                database.ids.kind,
                None,
                Some(&mut query),
                Some(&mut err)
            ),
            FactsErrorCode::FactsOk
        );
        assume_init(query)
    };

    let query = open_query();
    let handle = get_query(query).expect("the query is open");
    let (closed, code) = close_while_running(
        &handle.gate,
        || handle.run("long_call", NO_CANCEL, run_until_stopped),
        || outcome(|error| facts_query_close(query, error)),
    );
    assert_eq!(closed, calls_running("long_call"));
    assert_eq!(code, FactsErrorCode::FactsErrorInvalidHandle);

    let query = open_query();
    let handle = get_query(query).expect("the query is open");
    let (closed, code) = close_while_running(
        &handle.gate,
        || handle.run("long_call", NO_CANCEL, run_until_stopped),
        || outcome(|error| facts_partition_close(database.partition, error)),
    );
    assert_eq!(closed, calls_running("long_call"));
    assert_eq!(code, FactsErrorCode::FactsErrorInvalidHandle);
    assert_eq!(
        outcome(|error| facts_query_close(query, error)).0,
        FactsErrorCode::FactsErrorInvalidHandle
    );

    assert_eq!(close(database.engine).0, FactsErrorCode::FactsOk);
    database.delete();
}

#[test]
fn closing_a_hasher_waits_for_its_calls() {
    let mut hasher = MaybeUninit::uninit();
    let mut err = MaybeUninit::uninit();
    assert_eq!(
        facts_hasher_create(Some(&mut hasher), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let hasher = assume_init(hasher);
    let handle = get_hasher(hasher).expect("the hasher is open");

    let (closed, _) = close_while_running(
        &handle.gate,
        || {
            handle.run("long_call", |_| {
                wait_until(|| handle.gate.is_closed());
                Err(Failure::cancelled())
            })
        },
        || outcome(|error| facts_hasher_close(hasher, error)),
    );

    assert_eq!(closed, calls_running("long_call"));
}

#[test]
fn a_call_that_the_host_cancelled_still_counts_until_it_ends() {
    let database = Database::create("close-cancelled");
    let mut err = MaybeUninit::uninit();
    let mut cancel = MaybeUninit::uninit();
    assert_eq!(
        facts_cancel_create(Some(&mut cancel), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let cancel = assume_init(cancel);
    let partition = get_partition(database.partition).expect("the partition is open");

    let (closed, code) = close_while_running(
        &partition.gate,
        || {
            partition.run("long_call", cancel, |stopped| {
                wait_until(|| partition.engine.gate.is_closed());
                run_until_stopped(stopped)
            })
        },
        || {
            assert_eq!(
                facts_cancel(cancel, Some(&mut err)),
                FactsErrorCode::FactsOk
            );
            close(database.engine)
        },
    );

    assert_eq!(closed, calls_running("long_call"));
    assert_eq!(code, FactsErrorCode::FactsErrorCancelled);
    assert_eq!(
        facts_cancel_close(cancel, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    database.delete();
}

#[test]
fn a_save_that_waits_for_the_engine_saves_nothing_after_closing() {
    let database = Database::create("close-waiting-save");
    let handle = database.handle();
    let changes = prepare_unsaved_change_set(database.engine, database.partition, &database.ids);
    let changes_ref = as_mut(changes);

    let (closed, saved) = thread::scope(|scope| {
        // Like another call that uses the database.
        let state = lock(&handle.state).expect("the engine is not poisoned");
        let saving = scope.spawn(|| {
            let mut counts = MaybeUninit::uninit();
            outcome(|error| {
                facts_change_set_save(Some(changes_ref), NO_CANCEL, Some(&mut counts), error)
            })
        });
        wait_until(|| handle.gate.is_running("facts_change_set_save"));
        let closing = scope.spawn(|| close(database.engine));
        wait_until(|| handle.gate.is_closed());
        assert!(!closing.is_finished());
        drop(state);
        (
            closing.join().expect("closing does not panic"),
            saving.join().expect("saving does not panic"),
        )
    });

    assert_eq!(closed, calls_running("facts_change_set_save"));
    assert_eq!(saved.0, FactsErrorCode::FactsErrorInvalidHandle);
    assert!(!database.has_facts());
    free_change_set(changes);
    database.delete();
}

/// Records, retracts and rescans.
fn change_everything(changes: &mut FactsChangeSet, kind: u32, batch: &FactsBatch) {
    for code in [
        outcome(|error| {
            facts_change_set_record(Some(&mut *changes), Some(batch), empty_txt(), error)
        }),
        outcome(|error| {
            facts_change_set_retract(Some(&mut *changes), Some(batch), empty_txt(), error)
        }),
        outcome(|error| {
            facts_change_set_rescan(Some(&mut *changes), kind, Some(batch), empty_txt(), error)
        }),
    ] {
        assert_eq!(code.0, FactsErrorCode::FactsErrorInvalidHandle);
    }
}

#[test]
fn after_closing_a_batch_can_be_filled_but_not_recorded() {
    let database = Database::create("close-batches");
    let mut err = MaybeUninit::uninit();
    let mut batch = MaybeUninit::uninit();
    assert_eq!(
        facts_batch_create(database.engine, Some(&mut batch), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let batch = assume_init(batch);
    let of_closed_partition =
        prepare_unsaved_change_set(database.engine, database.partition, &database.ids);
    let other_partition = open_partition(
        database.engine,
        "other",
        &[empty_txt(), empty_txt()],
        FactsPartitionMode::FactsPartitionCreate,
    );
    let of_closed_engine =
        prepare_unsaved_change_set(database.engine, other_partition, &database.ids);

    assert_eq!(
        facts_partition_close(database.partition, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    change_everything(
        as_mut(of_closed_partition),
        database.ids.kind,
        as_ref(batch),
    );

    assert_eq!(close(database.engine).0, FactsErrorCode::FactsOk);
    assert_eq!(
        facts_batch_add(Some(as_mut(batch)), database.ids.kind, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_batch_set_integer(Some(as_mut(batch)), database.ids.p_int, 1, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    change_everything(as_mut(of_closed_engine), database.ids.kind, as_ref(batch));

    free_batch(batch);
    free_change_set(of_closed_partition);
    free_change_set(of_closed_engine);
    database.delete();
}

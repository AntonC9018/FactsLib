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
pub(super) fn outcome(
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

pub(super) fn close(engine: FactsEngine) -> (FactsErrorCode, String) {
    outcome(|error| facts_close(engine, error))
}

pub(super) fn calls_running(names: &str) -> (FactsErrorCode, String) {
    (FactsErrorCode::FactsErrorCallsRunning, names.to_owned())
}

pub(super) fn wait_until(condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(30), "waited too long");
        thread::sleep(Duration::from_millis(1));
    }
}

/// Works like a long call that checks often whether it must stop.
pub(super) fn run_until_stopped(stopped: &AtomicBool) -> Result<(), Failure> {
    wait_until(|| stopped.load(Ordering::Acquire));
    Err(Failure::cancelled())
}

/// Runs `close` once `gate` has let `running` in, and returns the outcome of `close` and the code of
/// `running`.
pub(super) fn close_while_running(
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
fn change_everything(changes: &mut FactsChangeSet, kind: FactsKindId, batch: &FactsBatch) {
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

#[test]
fn query_next_when_done_still_honors_cancellation_and_close() {
    let database = Database::create("query-done-stopped");
    let mut err = MaybeUninit::uninit();
    let mut query_out = MaybeUninit::uninit();
    assert_eq!(
        facts_query_current(
            database.partition,
            database.ids.kind,
            None,
            Some(&mut query_out),
            Some(&mut err),
        ),
        FactsErrorCode::FactsOk
    );
    let query = assume_init(query_out);

    // Exhaust the empty query so `query_state.done` becomes true.
    let mut data_out = MaybeUninit::uninit();
    assert_eq!(
        facts_query_next(query, 10, NO_CANCEL, Some(&mut data_out), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert!(assume_init(data_out).is_null());

    // A cancelled token must still fail with FACTS_ERROR_CANCELLED.
    let mut cancel_out = MaybeUninit::uninit();
    assert_eq!(
        facts_cancel_create(Some(&mut cancel_out), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let cancel = assume_init(cancel_out);
    assert_eq!(
        facts_cancel(cancel, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_query_next(query, 10, cancel, Some(&mut data_out), Some(&mut err)),
        FactsErrorCode::FactsErrorCancelled
    );
    assert_eq!(
        facts_cancel_close(cancel, Some(&mut err)),
        FactsErrorCode::FactsOk
    );

    // A query_next waiting on `handle.state` when the query is closed must fail with INVALID_HANDLE,
    // even if `query_state.done` is true when it wakes up.
    let handle = get_query(query).expect("the query is open");
    let (closed, next_code) = thread::scope(|scope| {
        let state = lock(&handle.state).expect("the query is not poisoned");
        let reading = scope.spawn(|| {
            let mut out = MaybeUninit::uninit();
            outcome(|error| facts_query_next(query, 10, NO_CANCEL, Some(&mut out), error)).0
        });
        wait_until(|| handle.gate.is_running("facts_query_next"));
        let closing = scope.spawn(|| outcome(|error| facts_query_close(query, error)));
        wait_until(|| handle.gate.is_closed());
        drop(state);
        (
            closing.join().expect("closing does not panic"),
            reading.join().expect("reading does not panic"),
        )
    });
    assert_eq!(closed, calls_running("facts_query_next"));
    assert_eq!(next_code, FactsErrorCode::FactsErrorInvalidHandle);

    assert_eq!(close(database.engine).0, FactsErrorCode::FactsOk);
    database.delete();
}

#[test]
fn a_hasher_call_waiting_for_the_hasher_fails_after_closing() {
    let mut hasher_out = MaybeUninit::uninit();
    let mut err = MaybeUninit::uninit();
    assert_eq!(
        facts_hasher_create(Some(&mut hasher_out), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let hasher = assume_init(hasher_out);
    let handle = get_hasher(hasher).expect("the hasher is open");

    let (closed, update_code) = thread::scope(|scope| {
        let state = lock(&handle.state).expect("the hasher is not poisoned");
        let updating =
            scope.spawn(|| outcome(|error| facts_hasher_update(hasher, txt("hello"), error)).0);
        wait_until(|| handle.gate.is_running("facts_hasher_update"));
        let closing = scope.spawn(|| outcome(|error| facts_hasher_close(hasher, error)));
        wait_until(|| handle.gate.is_closed());
        drop(state);
        (
            closing.join().expect("closing does not panic"),
            updating.join().expect("updating does not panic"),
        )
    });

    assert_eq!(closed, calls_running("facts_hasher_update"));
    assert_eq!(update_code, FactsErrorCode::FactsErrorInvalidHandle);
}

#[test]
fn closing_a_poisoned_engine_makes_its_data_and_change_sets_report_invalid_handle() {
    let database = Database::create("close-poisoned-children");
    let mut err = MaybeUninit::uninit();
    let saved_cs = prepare_unsaved_change_set(database.engine, database.partition, &database.ids);
    let mut counts = MaybeUninit::uninit();
    assert_eq!(
        facts_change_set_save(
            Some(as_mut(saved_cs)),
            NO_CANCEL,
            Some(&mut counts),
            Some(&mut err)
        ),
        FactsErrorCode::FactsOk
    );
    free_change_set(saved_cs);

    let data = first_page(database.partition, database.ids.kind);
    assert!(!data.is_null());
    let unsaved_cs = prepare_unsaved_change_set(database.engine, database.partition, &database.ids);
    let mut batch_out = MaybeUninit::uninit();
    assert_eq!(
        facts_batch_create(database.engine, Some(&mut batch_out), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let batch = assume_init(batch_out);

    let handle = database.handle();
    let panicked = crate::guard::catch(|| {
        crate::guard::call_engine(&handle, || -> Result<(), Failure> {
            panic!("boom");
        })
    });
    assert!(panicked.is_err());

    assert_eq!(close(database.engine).0, FactsErrorCode::FactsOk);

    let mut row_count = MaybeUninit::uninit();
    assert_eq!(
        facts_row_count(Some(as_ref(data)), 0, Some(&mut row_count)),
        FactsErrorCode::FactsErrorInvalidHandle
    );
    let mut val = MaybeUninit::uninit();
    let mut present = MaybeUninit::uninit();
    assert_eq!(
        facts_get_integer(
            Some(as_ref(data)),
            row_at(0),
            database.ids.p_int,
            Some(&mut val),
            Some(&mut present),
        ),
        FactsErrorCode::FactsErrorInvalidHandle
    );
    assert_eq!(
        facts_change_set_record(
            Some(as_mut(unsaved_cs)),
            Some(as_ref(batch)),
            empty_txt(),
            Some(&mut err),
        ),
        FactsErrorCode::FactsErrorInvalidHandle
    );
    assert_eq!(
        facts_change_set_save(
            Some(as_mut(unsaved_cs)),
            NO_CANCEL,
            Some(&mut counts),
            Some(&mut err),
        ),
        FactsErrorCode::FactsErrorInvalidHandle
    );

    free_batch(batch);
    free_change_set(unsaved_cs);
    free_data(data);
    database.delete();
}

#[test]
fn closing_a_parent_closes_its_child_gates() {
    let database = Database::create("close-parent-child-gates");
    let mut err = MaybeUninit::uninit();
    let open_query = |partition| {
        let mut query_err = MaybeUninit::uninit();
        let mut query_out = MaybeUninit::uninit();
        assert_eq!(
            facts_query_current(
                partition,
                database.ids.kind,
                None,
                Some(&mut query_out),
                Some(&mut query_err),
            ),
            FactsErrorCode::FactsOk
        );
        assume_init(query_out)
    };

    let first_query = open_query(database.partition);
    let first_query_handle = get_query(first_query).expect("the query is open");
    assert_eq!(
        facts_partition_close(database.partition, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert!(first_query_handle.gate.is_closed());

    let second_partition = open_partition(
        database.engine,
        "second",
        &[empty_txt(), empty_txt()],
        FactsPartitionMode::FactsPartitionCreate,
    );
    let second_query = open_query(second_partition);
    let second_partition_handle = get_partition(second_partition).expect("the partition is open");
    let second_query_handle = get_query(second_query).expect("the query is open");

    assert_eq!(close(database.engine).0, FactsErrorCode::FactsOk);
    assert!(second_partition_handle.gate.is_closed());
    assert!(second_query_handle.gate.is_closed());

    database.delete();
}

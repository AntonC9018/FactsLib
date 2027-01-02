//! Rules, runs, frontiers and chunks.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;

mod files;
mod lookups;
mod publishing;
mod queries;

use super::closing::{
    calls_running, close, close_while_running, outcome, run_until_stopped, wait_until,
};
use super::*;
use crate::claimed_jobs::{
    FactsClaimedJobs, facts_claimed_jobs_count, facts_claimed_jobs_facts, facts_claimed_jobs_free,
    facts_input_count, facts_input_row, facts_job_attempt,
};
use crate::error::Failure;
use crate::handles::{
    FactsChunk, FactsFrontier, FactsRun, get_chunk, get_engine, get_frontier, get_run,
};
use crate::rules::{
    FactsCardinality, FactsInputDeclaration, FactsInputRole, FactsRuleDeclaration,
    facts_input_invalidated_only_by_existence, facts_input_invalidated_when_any_of_these_change,
    facts_rule_add_input, facts_rule_add_output, facts_rule_at, facts_rule_count, facts_rule_id,
    facts_schema_add_rule,
};
use crate::runs::{
    FactsChunkCounts, FactsJobCounts, FactsOptions, close_runs, facts_chunk_finish, facts_complete,
    facts_fail, facts_frontier_claim, facts_frontier_close, facts_frontier_open, facts_run_close,
    facts_run_finish, facts_run_start,
};
use crate::types::{FactsAttemptId, FactsInputId, FactsPropertyIds, FactsRuleId, FactsRunId};

const PAGE: FactsKindId = FactsKindId { number: 0 };
const CLASS: FactsKindId = FactsKindId { number: 1 };
const REPORT: FactsKindId = FactsKindId { number: 2 };
const NAME: FactsPropertyId = FactsPropertyId { number: 0 };
const TEXT: FactsPropertyId = FactsPropertyId { number: 1 };

const SUMMARY: FactsRuleId = FactsRuleId { number: 0 };
const CLASSIFY: FactsRuleId = FactsRuleId { number: 1 };

/// What `classify` reads.
const PAGE_INPUT: FactsInputId = FactsInputId {
    rule: CLASSIFY,
    number: 0,
};

const OK: (FactsErrorCode, String) = (FactsErrorCode::FactsOk, String::new());

/// Calls a C function whose last parameters are where it writes a value and its error.
fn read<T>(
    call: impl FnOnce(
        Option<&mut MaybeUninit<T>>,
        Option<&mut MaybeUninit<FactsError>>,
    ) -> FactsErrorCode,
) -> T {
    let mut value = poisoned_uninit();
    assert_eq!(outcome(|error| call(Some(&mut value), error)), OK);
    assume_init(value)
}

fn rule_named(name: &str) -> FactsRuleDeclaration {
    FactsRuleDeclaration {
        name: txt(name),
        implementation_version: FactsImplementationVersion { number: 1 },
    }
}

fn page_input(role: MaybeUninit<FactsInputRole>) -> FactsInputDeclaration {
    FactsInputDeclaration {
        name: txt("Page"),
        kind: PAGE,
        role,
    }
}

/// `summary` outputs a report for the whole partition, and `classify` a class for each page.
fn build_schema() -> *mut FactsSchema {
    let pointer = read(|schema, error| facts_schema_create(schema, error));
    let schema = as_mut(pointer);
    for name in ["page", "class", "report"] {
        let kind = read(|kind, error| facts_schema_add_kind(Some(schema), txt(name), kind, error));
        let value = FactsKeep::FactsKeepValue;
        add_prop(schema, kind, "name", FactsType::FactsText, value, KEY);
        add_prop(schema, kind, "text", FactsType::FactsText, value, 0);
    }
    for (rule, output) in [("summary", REPORT), ("classify", CLASS)] {
        let rule = read(|id, error| {
            facts_schema_add_rule(Some(schema), Some(&rule_named(rule)), id, error)
        });
        let one = MaybeUninit::new(FactsCardinality::FactsOne);
        let added = outcome(|error| facts_rule_add_output(Some(schema), rule, output, one, error));
        assert_eq!(added, OK);
    }
    let anchor = MaybeUninit::new(FactsInputRole::FactsAnchor);
    let input = read(|input, error| {
        facts_rule_add_input(
            Some(schema),
            CLASSIFY,
            Some(&page_input(anchor)),
            input,
            error,
        )
    });
    assert_eq!(input, PAGE_INPUT);
    pointer
}

/// Calls `facts_input_invalidated_when_any_of_these_change`.
fn invalidated_by(
    schema: *mut FactsSchema,
    input: FactsInputId,
    items: &[FactsPropertyId],
) -> (FactsErrorCode, String) {
    let properties = FactsPropertyIds {
        items: items.as_ptr(),
        count: u32::try_from(items.len()).expect("few properties"),
    };
    // SAFETY: `properties` points to `items`.
    outcome(|error| unsafe {
        facts_input_invalidated_when_any_of_these_change(
            Some(as_mut(schema)),
            input,
            properties,
            error,
        )
    })
}

#[test]
fn what_invalidates_an_input_is_declared_once() {
    let schema = build_schema();
    let null = FactsPropertyIds {
        items: null(),
        count: 1,
    };
    // SAFETY: NULL is refused before it is read.
    let result = outcome(|error| unsafe {
        facts_input_invalidated_when_any_of_these_change(
            Some(as_mut(schema)),
            PAGE_INPUT,
            null,
            error,
        )
    });
    assert_eq!(result.0, FactsErrorCode::FactsErrorInvalidArgument);
    let other_input = FactsInputId {
        rule: SUMMARY,
        number: 0,
    };
    let unknown = FactsPropertyId { number: 9 };
    for (input, properties, detail) in [
        (PAGE_INPUT, &[][..], "at least one property"),
        (PAGE_INPUT, &[unknown], "no property 9"),
        (PAGE_INPUT, &[TEXT, TEXT], "given twice"),
        (other_input, &[TEXT], "'summary' has no input 0"),
    ] {
        let result = invalidated_by(schema, input, properties);
        assert_eq!(result.0, FactsErrorCode::FactsErrorInvalidDeclaration);
        assert!(result.1.contains(detail), "{}", result.1);
    }

    assert_eq!(invalidated_by(schema, PAGE_INPUT, &[TEXT]), OK);
    let again = outcome(|error| {
        facts_input_invalidated_only_by_existence(Some(as_mut(schema)), PAGE_INPUT, error)
    });
    assert_eq!(again.0, FactsErrorCode::FactsErrorInvalidDeclaration);
    free_schema(schema);
}

/// An open partition with two pages.
struct Host {
    dir: PathBuf,
    path: String,
    schema: *mut FactsSchema,
    engine: FactsEngine,
    partition: FactsPartition,
}

impl Host {
    fn create(name: &str) -> Self {
        Self::create_with(name, build_schema())
    }

    fn create_with(name: &str, schema: *mut FactsSchema) -> Self {
        let dir = temp_dir(name);
        let path = dir.join("facts.db").to_string_lossy().into_owned();
        let mode = FactsOpenMode::FactsOpenOrCreate;
        let engine = open_engine(&path, mode, as_ref(schema));
        assert_eq!(outcome(|error| facts_migrate(engine, error)), OK);
        let output_folders = as_ref(schema).inner.output_folders().len();
        let outputs = vec![empty_txt(); output_folders];
        let partition =
            read(|partition, error| open_with_outputs(engine, &outputs, partition, error));
        let host = Self {
            dir,
            path,
            schema,
            engine,
            partition,
        };
        host.record_pages();
        host
    }

    fn record_pages(&self) {
        let changes =
            read(|changes, error| facts_change_set_create(self.partition, changes, error));
        let pages = self.batch(PAGE, &[("a", "first"), ("b", "second")]);
        let recorded = outcome(|error| {
            facts_change_set_record(
                Some(as_mut(changes)),
                Some(as_ref(pages)),
                empty_txt(),
                error,
            )
        });
        assert_eq!(recorded, OK);
        let counts = read(|counts, error| {
            facts_change_set_save(Some(as_mut(changes)), NO_CANCEL, counts, error)
        });
        assert_eq!(counts.added, 2);
        free_batch(pages);
        free_change_set(changes);
    }

    fn batch(&self, kind: FactsKindId, facts: &[(&str, &str)]) -> *mut FactsBatch {
        let pointer = read(|batch, error| facts_batch_create(self.engine, batch, error));
        let batch = as_mut(pointer);
        for (name, text) in facts {
            assert_eq!(outcome(|e| facts_batch_add(Some(batch), kind, e)), OK);
            for (property, value) in [(NAME, name), (TEXT, text)] {
                let set =
                    outcome(|error| facts_batch_set_text(Some(batch), property, txt(value), error));
                assert_eq!(set, OK);
            }
        }
        pointer
    }

    fn start_run(&self) -> (FactsRun, FactsRunId) {
        let mut id = poisoned_uninit();
        let run = read(|run, error| facts_run_start(self.partition, run, Some(&mut id), error));
        (run, assume_init(id))
    }

    fn complete(
        &self,
        chunk: FactsChunk,
        attempt: FactsAttemptId,
        kind: FactsKindId,
        name: &str,
    ) -> (FactsErrorCode, String) {
        let facts = self.batch(kind, &[(name, "")]);
        let result = outcome(|error| facts_complete(chunk, attempt, Some(as_ref(facts)), error));
        free_batch(facts);
        result
    }

    /// Opens the database again after the engine was closed.
    fn reopen(&mut self) {
        let mode = FactsOpenMode::FactsOpenExisting;
        self.engine = open_engine(&self.path, mode, as_ref(self.schema));
        self.partition = open_only_partition(self.engine);
    }

    fn delete(self) {
        assert_eq!(close(self.engine), OK);
        free_schema(self.schema);
        remove_dir_quietly(&self.dir);
    }
}

fn open_only_partition(engine: FactsEngine) -> FactsPartition {
    read(|partition, error| open_with_outputs(engine, &[], partition, error))
}

fn open_with_outputs(
    engine: FactsEngine,
    outputs: &[FactsText],
    partition: Option<&mut MaybeUninit<FactsPartition>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    let key = read(|batch, error| facts_batch_create(engine, batch, error));
    let added = outcome(|error| facts_batch_add(Some(as_mut(key)), FACTS_PARTITION_KEY, error));
    assert_eq!(added, OK);
    // SAFETY: `outputs` is valid during the call.
    let code = unsafe {
        facts_partition_open(
            engine,
            Some(as_ref(key)),
            MaybeUninit::new(FactsPartitionMode::FactsPartitionOpenOrCreate),
            NO_FOLDERS,
            texts(outputs),
            partition,
            error,
        )
    };
    free_batch(key);
    code
}

fn open_frontier(run: FactsRun, rule: FactsRuleId) -> (FactsFrontier, FactsJobCounts) {
    let mut counts = poisoned_uninit();
    let frontier = read(|frontier, error| {
        facts_frontier_open(
            run,
            rule,
            null(),
            NO_CANCEL,
            frontier,
            Some(&mut counts),
            error,
        )
    });
    (frontier, assume_init(counts))
}

fn claim(frontier: FactsFrontier, max_jobs: u32) -> (FactsChunk, *mut FactsClaimedJobs) {
    let mut jobs = poisoned_uninit();
    let chunk = read(|chunk, error| {
        facts_frontier_claim(frontier, max_jobs, NO_CANCEL, chunk, Some(&mut jobs), error)
    });
    (chunk, assume_init(jobs))
}

/// Claims all jobs of a rule.
fn claim_all(run: FactsRun, rule: FactsRuleId) -> (FactsChunk, *mut FactsClaimedJobs) {
    let (frontier, _) = open_frontier(run, rule);
    claim(frontier, 100)
}

fn finish(chunk: FactsChunk) -> FactsChunkCounts {
    read(|counts, error| facts_chunk_finish(chunk, false, counts, error))
}

fn read_code<T>(call: impl FnOnce(Option<&mut MaybeUninit<T>>) -> FactsErrorCode) -> T {
    let mut value = poisoned_uninit();
    assert_eq!(call(Some(&mut value)), FactsErrorCode::FactsOk);
    assume_init(value)
}

fn free_jobs(jobs: *mut FactsClaimedJobs) {
    // SAFETY: the tests free them once.
    unsafe { facts_claimed_jobs_free(jobs) };
}

fn facts_of(jobs: *const FactsClaimedJobs) -> *const FactsData {
    read_code(|facts| facts_claimed_jobs_facts(Some(as_ref(jobs)), facts))
}

fn attempt_of(jobs: *const FactsClaimedJobs, job: u32) -> FactsAttemptId {
    let jobs = Some(as_ref(jobs));
    read_code(|attempt| facts_job_attempt(jobs, job, attempt))
}

/// The name of the page that a job of `classify` reads.
fn page_of(pointer: *const FactsClaimedJobs, job: u32) -> String {
    let jobs = Some(as_ref(pointer));
    assert_eq!(
        read_code(|count| facts_input_count(jobs, job, PAGE_INPUT, count)),
        1
    );
    let row = read_code(|row| facts_input_row(jobs, job, PAGE_INPUT, 0, row));
    name_at(facts_of(pointer), row)
}

fn name_at(data: *const FactsData, row: FactsRow) -> String {
    let data = Some(as_ref(data));
    let mut present = poisoned_uninit();
    let name = read_code(|name| facts_get_text(data, row, NAME, name, Some(&mut present)));
    assert!(assume_init(present));
    read_text(name).to_owned()
}

fn invalid_value(result: &(FactsErrorCode, String), detail: &str) {
    assert_eq!(result.0, FactsErrorCode::FactsErrorInvalidValue);
    assert!(result.1.contains(detail), "{}", result.1);
}

fn out_of_order(result: &(FactsErrorCode, String), detail: &str) {
    assert_eq!(result.0, FactsErrorCode::FactsErrorOutOfOrder);
    assert!(result.1.contains(detail), "{}", result.1);
}

#[test]
fn a_run_claims_jobs_and_saves_their_results() {
    let host = Host::create("run");
    let (run, _) = host.start_run();
    let (frontier, counts) = open_frontier(run, CLASSIFY);
    let expected = FactsJobCounts {
        to_run: 2,
        unchanged: 0,
        blocked: 0,
        several_found: 0,
        failed_before: 0,
        up_to_date: 0,
    };
    assert_eq!(counts, expected);

    let mut pages = Vec::new();
    loop {
        let (chunk, jobs) = claim(frontier, 1);
        if jobs.is_null() {
            assert_eq!(chunk.id, 0);
            break;
        }
        assert_eq!(
            read_code(|count| facts_claimed_jobs_count(Some(as_ref(jobs)), count)),
            1
        );
        let page = page_of(jobs, 0);
        let attempt = attempt_of(jobs, 0);
        assert_eq!(host.complete(chunk, attempt, CLASS, &page), OK);
        let expected = FactsChunkCounts {
            accepted: 1,
            rejected: 0,
            failed: 0,
            cancelled: 0,
        };
        assert_eq!(finish(chunk), expected);
        // The jobs stay readable.
        assert_eq!(page_of(jobs, 0), page);
        let late = host.complete(chunk, attempt, CLASS, &page);
        assert_eq!(late.0, FactsErrorCode::FactsErrorInvalidHandle);
        free_jobs(jobs);
        pages.push(page);
    }
    assert_eq!(pages, ["a", "b"]);
    assert_eq!(outcome(|error| facts_frontier_close(frontier, error)), OK);
    assert_eq!(outcome(|error| facts_run_finish(run, error)), OK);
    out_of_order(
        &outcome(|error| facts_run_finish(run, error)),
        "already ended",
    );
    assert_eq!(outcome(|error| facts_run_close(run, error)), OK);

    let classes = first_page(host.partition, CLASS);
    assert_eq!(
        read_code(|count| facts_row_count(Some(as_ref(classes)), 0, count)),
        2
    );
    free_data(classes);
    host.delete();
}

#[test]
fn the_getters_of_jobs_check_their_numbers() {
    let host = Host::create("job-getters");
    let (run, _) = host.start_run();
    let invalid = FactsErrorCode::FactsErrorInvalidArgument;

    // Without an anchor the jobs have no inputs, and there are no row sets.
    let (chunk, jobs) = claim_all(run, SUMMARY);
    let claimed = Some(as_ref(jobs));
    let mut number = poisoned_uninit();
    let input = FactsInputId {
        rule: SUMMARY,
        number: 0,
    };
    assert_eq!(
        facts_input_count(claimed, 0, input, Some(&mut number)),
        invalid
    );
    assert_eq!(
        facts_row_count(Some(as_ref(facts_of(jobs))), 0, Some(&mut number)),
        invalid
    );
    let attempt = attempt_of(jobs, 0);
    assert_eq!(host.complete(chunk, attempt, REPORT, "all"), OK);
    assert_eq!(finish(chunk).accepted, 1);
    free_jobs(jobs);

    let (_, jobs) = claim_all(run, CLASSIFY);
    let claimed = Some(as_ref(jobs));
    assert_eq!(page_of(jobs, 1), "b");
    let unknown = FactsInputId {
        rule: CLASSIFY,
        number: 1,
    };
    // `input` is of `summary`. An input with that number exists, but in `classify`.
    for (job, input, index) in [
        (2, PAGE_INPUT, 0),
        (0, unknown, 0),
        (0, input, 0),
        (0, PAGE_INPUT, 1),
    ] {
        let mut row = poisoned_uninit();
        let code = facts_input_row(claimed, job, input, index, Some(&mut row));
        assert_eq!(code, invalid);
        if index == 0 {
            let code = facts_input_count(claimed, job, input, Some(&mut number));
            assert_eq!(code, invalid);
        }
    }
    assert_eq!(facts_claimed_jobs_count(claimed, None), invalid);
    free_jobs(jobs);
    host.delete();
}

#[test]
fn rules_are_found_by_name_and_in_order() {
    let host = Host::create("rule-lookups");
    let engine = host.engine;
    assert_eq!(
        read(|count, error| facts_rule_count(engine, count, error)),
        2
    );
    let found = read(|rule, error| facts_rule_id(engine, txt("classify"), rule, error));
    assert_eq!(found, CLASSIFY);
    let order: Vec<FactsRuleId> = (0..2)
        .map(|position| read(|rule, error| facts_rule_at(engine, position, rule, error)))
        .collect();
    assert_eq!(order, [SUMMARY, CLASSIFY]);
    let mut rule = poisoned_uninit();
    let invalid = FactsErrorCode::FactsErrorInvalidArgument;
    let past_end = outcome(|error| facts_rule_at(engine, 2, Some(&mut rule), error));
    assert_eq!(past_end.0, invalid);
    let unknown = outcome(|error| facts_rule_id(engine, txt("x"), Some(&mut rule), error));
    assert_eq!(unknown.0, invalid);

    let schema = as_mut(host.schema);
    let declaration = FactsErrorCode::FactsErrorInvalidDeclaration;
    let duplicate = outcome(|error| {
        facts_schema_add_rule(
            Some(schema),
            Some(&rule_named("classify")),
            Some(&mut rule),
            error,
        )
    });
    assert_eq!(duplicate.0, declaration);
    let one = MaybeUninit::new(FactsCardinality::FactsOne);
    let twice = outcome(|error| facts_rule_add_output(Some(schema), CLASSIFY, CLASS, one, error));
    assert_eq!(twice.0, declaration);
    let unknown =
        outcome(|error| facts_rule_add_output(Some(schema), SUMMARY, PAGE, unknown_enum(), error));
    assert_eq!(unknown.0, invalid);
    let refused = outcome(|error| {
        facts_rule_add_input(
            Some(schema),
            SUMMARY,
            Some(&page_input(unknown_enum())),
            Some(&mut poisoned_uninit()),
            error,
        )
    });
    assert_eq!(refused.0, invalid);
    host.delete();
}

#[test]
fn failures_and_cancelled_jobs_are_counted() {
    let host = Host::create("job-failures");
    let (run, _) = host.start_run();
    let (chunk, jobs) = claim_all(run, CLASSIFY);
    let attempt = attempt_of(jobs, 0);
    let fail = |message| outcome(|error| facts_fail(chunk, attempt, message, empty_txt(), error));
    let not_utf8 = FactsText {
        data: b"\xFF".as_ptr(),
        length: 1,
    };
    assert_eq!(fail(not_utf8).0, FactsErrorCode::FactsErrorInvalidArgument);
    assert_eq!(fail(txt("unreadable")), OK);
    out_of_order(&fail(txt("again")), "already has");
    let other = attempt_of(jobs, 1);
    invalid_value(&host.complete(chunk, other, REPORT, "b"), "does not output");

    let counts = read(|counts, error| facts_chunk_finish(chunk, true, counts, error));
    assert_eq!((counts.failed, counts.cancelled), (1, 1));
    free_jobs(jobs);
    host.delete();
}

#[test]
fn a_second_run_is_refused_and_named() {
    let mut host = Host::create("second-run");
    let (_, first) = host.start_run();
    let (mut run, mut id) = (poisoned_uninit(), poisoned_uninit());
    let mut error = poisoned_uninit();
    let code = facts_run_start(
        host.partition,
        Some(&mut run),
        Some(&mut id),
        Some(&mut error),
    );
    assert_eq!(code, FactsErrorCode::FactsErrorRunAlreadyOpen);
    // SAFETY: the code tells that this member is set.
    let open = unsafe { assume_init(error).data.run_already_open.run };
    assert_eq!(open, first);

    // Closing the partition or the engine cancels the run.
    let closed = outcome(|error| facts_partition_close(host.partition, error));
    assert_eq!(closed, OK);
    host.partition = open_only_partition(host.engine);
    let _ = host.start_run();
    assert_eq!(close(host.engine), OK);
    host.reopen();
    let _ = host.start_run();
    host.delete();
}

#[test]
fn closing_a_run_ends_what_it_has_open() {
    let host = Host::create("close-run");
    let (run, _) = host.start_run();
    let (frontier, _) = open_frontier(run, CLASSIFY);
    let (chunk, jobs) = claim(frontier, 1);
    let attempt = attempt_of(jobs, 0);
    out_of_order(&outcome(|e| facts_run_finish(run, e)), "open chunk");
    assert_eq!(outcome(|error| facts_run_close(run, error)), OK);

    let invalid = FactsErrorCode::FactsErrorInvalidHandle;
    assert_eq!(host.complete(chunk, attempt, CLASS, "a").0, invalid);
    assert_eq!(outcome(|e| facts_frontier_close(frontier, e)).0, invalid);
    assert_eq!(outcome(|e| facts_run_finish(run, e)).0, invalid);
    assert_eq!(outcome(|e| facts_run_close(run, e)).0, invalid);
    // Only the claimed job was tried, and only in that run.
    let (run, _) = host.start_run();
    assert_eq!(open_frontier(run, CLASSIFY).1.to_run, 2);
    free_jobs(jobs);
    host.delete();
}

#[test]
fn closing_a_run_or_frontier_stops_its_calls() {
    let host = Host::create("close-run-running");
    let (run, _) = host.start_run();
    let (frontier, _) = open_frontier(run, CLASSIFY);

    let handle = get_frontier(frontier).expect("the frontier is open");
    let (closed, code) = close_while_running(
        &handle.gate,
        || handle.run("long_call", NO_CANCEL, run_until_stopped),
        || outcome(|error| facts_frontier_close(frontier, error)),
    );
    assert_eq!(closed, calls_running("long_call"));
    assert_eq!(code, FactsErrorCode::FactsErrorInvalidHandle);

    let (_, jobs) = claim_all(run, CLASSIFY);
    let handle = get_run(run).expect("the run is open");
    let (closed, code) = close_while_running(
        &handle.gate,
        || handle.run("long_call", NO_CANCEL, run_until_stopped),
        || outcome(|error| facts_run_close(run, error)),
    );
    assert_eq!(closed, calls_running("long_call"));
    assert_eq!(code, FactsErrorCode::FactsErrorInvalidHandle);
    // It was closed and cancelled anyway.
    let _ = host.start_run();
    free_jobs(jobs);
    host.delete();
}

#[test]
fn recording_a_result_does_not_wait_for_the_engine() {
    let host = Host::create("complete-while-busy");
    let (run, _) = host.start_run();
    let (chunk, jobs) = claim_all(run, CLASSIFY);
    let attempt = attempt_of(jobs, 0);
    let engine = get_engine(host.engine).expect("the engine is open");
    let busy = engine.state.lock().expect("nothing panicked");
    let facts = host.batch(CLASS, &[("a", "")]);
    let completed = outcome(|error| facts_complete(chunk, attempt, Some(as_ref(facts)), error));
    drop(busy);
    assert_eq!(completed, OK);
    free_batch(facts);
    free_jobs(jobs);
    host.delete();
}

#[test]
fn a_run_that_its_partition_closed_first_is_closed() {
    let host = Host::create("close-run-with-partition");
    let (run, _) = host.start_run();
    let handle = get_run(run).expect("the run is open");
    let engine = get_engine(host.engine).expect("the engine is open");
    thread::scope(|scope| {
        let mut state = engine.state.lock().expect("nothing panicked");
        let closing = scope.spawn(|| outcome(|error| facts_run_close(run, error)));
        wait_until(|| handle.gate.is_closed());
        assert!(close_runs(&engine, &mut state, None).is_ok());
        drop(state);
        let closed = closing.join().expect("the call does not panic");
        assert_eq!(closed.0, FactsErrorCode::FactsErrorInvalidHandle);
    });
    host.delete();
}

#[test]
fn closing_a_run_after_a_panic_releases_its_lock() {
    let host = Host::create("close-run-after-panic");
    let (run, _) = host.start_run();
    let engine = get_engine(host.engine).expect("the engine is open");
    let panicked = crate::guard::catch(|| {
        crate::guard::call_engine(&engine, || -> Result<(), Failure> { panic!("boom") })
    });
    assert!(panicked.is_err());
    assert_eq!(outcome(|error| facts_run_close(run, error)), OK);
    // The engine holds the lock.
    let state = engine.state.lock().expect("nothing panicked");
    assert!(state.engine.is_none());
    drop(state);
    host.delete();
}

#[test]
fn a_result_that_waits_for_the_chunk_to_end_is_refused() {
    let host = Host::create("complete-while-finishing");
    let (run, _) = host.start_run();
    let (chunk, jobs) = claim_all(run, CLASSIFY);
    let attempt = attempt_of(jobs, 0);
    let handle = get_chunk(chunk).expect("the chunk is open");
    let run_handle = get_run(run).expect("the run is open");
    thread::scope(|scope| {
        let mut state = handle.state.lock().expect("nothing panicked");
        let late = scope
            .spawn(|| outcome(|error| facts_fail(chunk, attempt, txt("late"), empty_txt(), error)));
        wait_until(|| run_handle.gate.is_running("facts_fail"));
        *state = None;
        drop(state);
        let late = late.join().expect("the call does not panic");
        assert_eq!(late.0, FactsErrorCode::FactsErrorInvalidHandle);
    });
    free_jobs(jobs);
    host.delete();
}

#[test]
fn a_cancelled_frontier_call_changes_nothing() {
    let host = Host::create("cancel-claim");
    let (run, _) = host.start_run();
    let (frontier, _) = open_frontier(run, CLASSIFY);
    let cancel = read(|cancel, error| facts_cancel_create(cancel, error));
    assert_eq!(outcome(|error| facts_cancel(cancel, error)), OK);

    let mut other = poisoned_uninit();
    let mut counts = poisoned_uninit();
    let opened = outcome(|error| {
        facts_frontier_open(
            run,
            CLASSIFY,
            null(),
            cancel,
            Some(&mut other),
            Some(&mut counts),
            error,
        )
    });
    assert_eq!(opened.0, FactsErrorCode::FactsErrorCancelled);
    let (mut chunk, mut jobs) = (poisoned_uninit(), poisoned_uninit());
    let claimed = outcome(|error| {
        facts_frontier_claim(
            frontier,
            1,
            cancel,
            Some(&mut chunk),
            Some(&mut jobs),
            error,
        )
    });
    assert_eq!(claimed.0, FactsErrorCode::FactsErrorCancelled);
    let (_, jobs) = claim(frontier, 100);
    assert_eq!(
        read_code(|count| facts_claimed_jobs_count(Some(as_ref(jobs)), count)),
        2
    );
    free_jobs(jobs);

    let options = std::ptr::dangling::<FactsOptions>();
    let with_options = outcome(|error| {
        facts_frontier_open(
            run,
            CLASSIFY,
            options,
            NO_CANCEL,
            Some(&mut other),
            Some(&mut counts),
            error,
        )
    });
    assert_eq!(with_options.0, FactsErrorCode::FactsErrorInvalidArgument);
    assert_eq!(outcome(|error| facts_cancel_close(cancel, error)), OK);
    host.delete();
}

#[test]
fn the_run_of_a_poisoned_engine_can_be_closed() {
    let host = Host::create("poisoned-run");
    let (run, _) = host.start_run();
    let (frontier, _) = open_frontier(run, CLASSIFY);
    let engine = Arc::clone(&get_run(run).expect("the run is open").partition.engine);
    engine.poisoned.store(true, Ordering::Release);

    let internal = FactsErrorCode::FactsErrorInternal;
    assert_eq!(outcome(|error| facts_run_finish(run, error)).0, internal);
    assert_eq!(outcome(|error| facts_frontier_close(frontier, error)), OK);
    assert_eq!(outcome(|error| facts_run_close(run, error)), OK);
    let closed: Result<_, Failure> = get_run(run);
    assert_eq!(
        closed.err().map(|failure| failure.code),
        Some(FactsErrorCode::FactsErrorInvalidHandle)
    );
    host.delete();
}

//! Queries of jobs, attempts, runs, lineage and manual entries.

use std::ptr::null_mut;

use super::*;
use crate::changes::facts_change_set_add_manual_entries;
use crate::data::facts_row_set_kind;
use crate::history::{
    FactsAttemptEnding, FactsAttemptPage, FactsRunEnding, facts_attempt_page_count,
    facts_attempt_page_facts, facts_attempt_page_free, facts_get_attempt, facts_get_attempt_change,
    facts_get_run, facts_query_attempt_details, facts_query_attempts, facts_query_next_attempts,
    facts_query_next_runs, facts_query_run_attempt_details, facts_query_run_attempts,
    facts_query_runs, facts_run_page_count, facts_run_page_free,
};
use crate::job_queries::{
    FactsJob, FactsJobPage, FactsJobStates, FactsStaleReasons, facts_get_fact_without_match,
    facts_get_job, facts_get_job_above, facts_get_job_change, facts_get_missing_input,
    facts_job_page_count, facts_job_page_facts, facts_job_page_free, facts_query_job_details,
    facts_query_jobs, facts_query_next_jobs,
};
use crate::lineage::{
    FactsLineage, facts_get_lineage_fact, facts_get_lineage_job, facts_get_lineage_read,
    facts_get_lineage_read_fact, facts_lineage_fact_count, facts_lineage_facts, facts_lineage_free,
    facts_lineage_job_count, facts_query_lineage,
};
use crate::query::facts_query_manual_entries;
use crate::reports::{
    facts_get_manual_entry, facts_manual_entry_page_count, facts_manual_entry_page_facts,
    facts_manual_entry_page_free, facts_query_next_manual_entries,
};
use crate::types::FACTS_ALL_RULES;

const STALE: u32 = FactsJobStates::FactsJobStale.bits();
const UP_TO_DATE: u32 = FactsJobStates::FactsJobUpToDate.bits();
const NEVER_RAN: u32 = FactsStaleReasons::FactsStaleNeverRan.bits();
const INPUTS_CHANGED: u32 = FactsStaleReasons::FactsStaleInputsChanged.bits();
const NOT_ACCEPTED: u32 = FactsStaleReasons::FactsStaleLatestAttemptNotAccepted.bits();

/// The message of a call that refuses an argument.
fn refusal(call: impl FnOnce(Option<&mut MaybeUninit<FactsError>>) -> FactsErrorCode) -> String {
    let mut error = poisoned_uninit();
    let code = call(Some(&mut error));
    assert_eq!(code, FactsErrorCode::FactsErrorInvalidArgument);
    read_text(assume_init(error).message).to_owned()
}

fn close_query(query: FactsQuery) {
    assert_eq!(outcome(|error| facts_query_close(query, error)), OK);
}

fn next_jobs(query: FactsQuery, max_rows: u32) -> *mut FactsJobPage {
    read(|page, error| facts_query_next_jobs(query, max_rows, NO_CANCEL, page, error))
}

/// The first page.
fn jobs_of(partition: FactsPartition, rule: FactsRuleId, states: u32) -> *mut FactsJobPage {
    let states = combine_flags(states);
    let query =
        read(|query, error| facts_query_job_details(partition, rule, states, None, query, error));
    let page = next_jobs(query, 10);
    close_query(query);
    page
}

fn job_at(page: *const FactsJobPage, index: u32) -> FactsJob {
    read_code(|job| facts_get_job(Some(as_ref(page)), index, job))
}

fn free_page(page: *mut FactsJobPage) {
    // SAFETY: the tests free every page once.
    unsafe { facts_job_page_free(page) };
}

/// Runs all jobs of `classify`. The one of page b fails.
fn classify(host: &Host) -> FactsRunId {
    let (run, id) = host.start_run();
    let (chunk, jobs) = claim_all(run, CLASSIFY);
    let done = host.complete(chunk, attempt_of(jobs, 0), CLASS, "a");
    assert_eq!(done, OK);
    let failed = outcome(|error| {
        let attempt = attempt_of(jobs, 1);
        facts_fail(chunk, attempt, txt("no page"), txt("details"), error)
    });
    assert_eq!(failed, OK);
    let _ = finish(chunk);
    free_jobs(jobs);
    assert_eq!(outcome(|error| facts_run_finish(run, error)), OK);
    assert_eq!(outcome(|error| facts_run_close(run, error)), OK);
    id
}

fn change_page(host: &Host, name: &str) {
    let changes = read(|changes, error| facts_change_set_create(host.partition, changes, error));
    let pages = host.batch(PAGE, &[(name, "changed")]);
    let recorded = outcome(|error| {
        let (changes, pages) = (Some(as_mut(changes)), Some(as_ref(pages)));
        facts_change_set_record(changes, pages, empty_txt(), error)
    });
    assert_eq!(recorded, OK);
    save(changes);
    free_batch(pages);
}

fn save(changes: *mut FactsChangeSet) {
    let _ = read(|counts, error| {
        facts_change_set_save(Some(as_mut(changes)), NO_CANCEL, counts, error)
    });
    free_change_set(changes);
}

#[test]
fn jobs_are_found_by_rule_and_state() {
    let host = Host::create("jobs");
    let page = jobs_of(host.partition, FACTS_ALL_RULES, STALE);
    let count = read_code(|count| facts_job_page_count(Some(as_ref(page)), count));
    assert_eq!(count, 3);
    let [summary, first, second] = [0, 1, 2].map(|index| job_at(page, index));
    assert_eq!(summary.job.rule, SUMMARY);
    assert!(!summary.job.has_key);
    assert!(first.job.has_key && second.job.has_key);
    let facts = read_code(|facts| facts_job_page_facts(Some(as_ref(page)), facts));
    assert_eq!(name_at(facts, first.job.key), "a");
    assert_eq!(name_at(facts, second.job.key), "b");
    for job in [summary, first, second] {
        assert_eq!(flags_of(&job.states), STALE);
        assert_eq!(flags_of(&job.reasons), NEVER_RAN);
        assert_eq!(read_text(job.error), "");
    }
    free_page(page);

    let _ = classify(&host);
    let page = jobs_of(host.partition, CLASSIFY, UP_TO_DATE);
    let done = job_at(page, 0);
    assert_eq!(flags_of(&done.states), UP_TO_DATE);
    assert_eq!(flags_of(&done.reasons), 0);
    let mut none = poisoned_uninit::<FactsJob>();
    assert_eq!(
        facts_get_job(Some(as_ref(page)), 1, Some(&mut none)),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    free_page(page);

    let failed = FactsJobStates::FactsJobFailed.bits();
    let page = jobs_of(host.partition, CLASSIFY, failed);
    let job = job_at(page, 0);
    assert_eq!(flags_of(&job.states), STALE | failed);
    assert_eq!(flags_of(&job.reasons), NOT_ACCEPTED);
    assert_eq!(read_text(job.error), "no page");
    assert_eq!(read_text(job.error_details), "details");
    free_page(page);
    host.delete();
}

#[test]
fn a_page_of_jobs_has_what_changed() {
    let host = Host::create("job-changes");
    let _ = classify(&host);
    change_page(&host, "a");
    let states = combine_flags(STALE);
    let query = read(|query, error| {
        facts_query_job_details(host.partition, CLASSIFY, states, None, query, error)
    });
    let pointer = next_jobs(query, 1);
    let page = Some(as_ref(pointer));
    let job = job_at(pointer, 0);
    assert_eq!(flags_of(&job.reasons), INPUTS_CHANGED);
    assert_eq!(job.change_count, 1);
    let change = read_code(|change| facts_get_job_change(page, 0, 0, change));
    assert_eq!(change.input, PAGE_INPUT);
    assert!(change.has_before && change.has_after);
    let facts = read_code(|facts| facts_job_page_facts(page, facts));
    let text_at = |row| {
        let mut present = poisoned_uninit();
        let facts = Some(as_ref(facts));
        let text = read_code(|text| facts_get_text(facts, row, TEXT, text, Some(&mut present)));
        read_text(text).to_owned()
    };
    assert_eq!(text_at(change.before), "first");
    assert_eq!(text_at(change.after), "changed");
    let out_of_range = [
        facts_get_job_change(page, 0, 1, Some(&mut poisoned_uninit())),
        facts_get_missing_input(page, 0, 0, Some(&mut poisoned_uninit())),
        facts_get_fact_without_match(page, 0, 0, 0, Some(&mut poisoned_uninit())),
        facts_get_job_above(page, 0, 0, Some(&mut poisoned_uninit())),
        facts_get_job(None, 0, Some(&mut poisoned_uninit())),
        facts_get_job(page, 0, None),
    ];
    assert_eq!(out_of_range, [FactsErrorCode::FactsErrorInvalidArgument; 6]);
    free_page(pointer);

    let second = next_jobs(query, 1);
    let facts = read_code(|facts| facts_job_page_facts(Some(as_ref(second)), facts));
    assert_eq!(name_at(facts, job_at(second, 0).job.key), "b");
    assert!(next_jobs(query, 1).is_null());
    close_query(query);

    assert_eq!(close(host.engine), OK);
    assert_eq!(
        facts_get_job(Some(as_ref(second)), 0, Some(&mut poisoned_uninit())),
        FactsErrorCode::FactsErrorInvalidHandle
    );
    free_page(second);
    free_schema(host.schema);
    remove_dir_quietly(&host.dir);
}

#[test]
fn queries_of_jobs_check_what_they_are_given() {
    let host = Host::create("job-arguments");
    let page_filter = read(|filter, error| facts_filter_create(host.engine, PAGE, filter, error));
    let added =
        outcome(|error| facts_filter_text(Some(as_mut(page_filter)), NAME, txt("b"), error));
    assert_eq!(added, OK);
    let filter = Some(as_ref(page_filter));
    let refused = |rule, states: u32, filter| {
        let states = combine_flags(states);
        let mut query = poisoned_uninit();
        refusal(|error| {
            facts_query_jobs(
                host.partition,
                rule,
                states,
                filter,
                Some(&mut query),
                error,
            )
        })
    };
    let unknown = FactsRuleId { number: 9 };
    for (message, expected) in [
        (refused(CLASSIFY, 0, None), "at least one state"),
        (refused(CLASSIFY, STALE | 64, None), "no unknown ones"),
        (refused(unknown, STALE, None), "out of range"),
        (refused(FACTS_ALL_RULES, STALE, filter), "must be NULL"),
        (refused(SUMMARY, STALE, filter), "without an anchor"),
    ] {
        assert!(message.contains(expected), "{message}");
    }

    let states = combine_flags(STALE);
    let query = read(|query, error| {
        facts_query_jobs(host.partition, CLASSIFY, states, filter, query, error)
    });
    let wrong = refusal(|error| {
        facts_query_next(query, 10, NO_CANCEL, Some(&mut poisoned_uninit()), error)
    });
    assert!(wrong.contains("does not read facts"), "{}", wrong);
    let page = next_jobs(query, 10);
    let facts = read_code(|facts| facts_job_page_facts(Some(as_ref(page)), facts));
    assert_eq!(name_at(facts, job_at(page, 0).job.key), "b");
    let count = read_code(|count| facts_job_page_count(Some(as_ref(page)), count));
    assert_eq!(count, 1);
    free_page(page);
    close_query(query);
    // SAFETY: nothing uses it any more.
    unsafe { facts_filter_free(page_filter) };
    host.delete();
}

fn free_attempts(page: *mut FactsAttemptPage) {
    // SAFETY: the tests free every page once.
    unsafe { facts_attempt_page_free(page) };
}

/// The first page.
fn attempts(query: FactsQuery) -> *mut FactsAttemptPage {
    let page = read(|page, error| facts_query_next_attempts(query, 10, NO_CANCEL, page, error));
    close_query(query);
    page
}

#[test]
fn attempts_and_runs_are_kept() {
    let host = Host::create("history");
    let first = classify(&host);
    change_page(&host, "a");
    let second = classify(&host);

    let query = read(|query, error| facts_query_runs(host.partition, query, error));
    let pointer = read(|page, error| facts_query_next_runs(query, 10, NO_CANCEL, page, error));
    close_query(query);
    let runs = Some(as_ref(pointer));
    assert_eq!(read_code(|count| facts_run_page_count(runs, count)), 2);
    let [latest, before] = [0, 1].map(|index| read_code(|run| facts_get_run(runs, index, run)));
    assert_eq!([latest.id, before.id], [second, first]);
    assert_eq!(latest.ending, FactsRunEnding::FactsRunFinished);
    assert!(latest.ended_at.ticks >= latest.started_at.ticks);
    // SAFETY: freed once.
    unsafe { facts_run_page_free(pointer) };

    let pointer = attempts(read(|query, error| {
        facts_query_run_attempt_details(host.partition, second, query, error)
    }));
    let page = Some(as_ref(pointer));
    assert_eq!(read_code(|count| facts_attempt_page_count(page, count)), 2);
    let [failed, accepted] =
        [0, 1].map(|index| read_code(|attempt| facts_get_attempt(page, index, attempt)));
    assert_eq!(failed.ending, FactsAttemptEnding::FactsAttemptFailed);
    assert_eq!(read_text(failed.error), "no page");
    assert_eq!(read_text(failed.error_details), "details");
    assert_eq!(flags_of(&failed.reasons), NOT_ACCEPTED);
    assert_eq!(accepted.ending, FactsAttemptEnding::FactsAttemptAccepted);
    assert_eq!(accepted.run, second);
    assert_eq!(accepted.implementation_version.number, 1);
    assert_eq!(flags_of(&accepted.reasons), INPUTS_CHANGED);
    assert_eq!(accepted.change_count, 1);
    let change = read_code(|change| facts_get_attempt_change(page, 1, 0, change));
    assert!(change.has_before && change.has_after);
    let facts = read_code(|facts| facts_attempt_page_facts(page, facts));
    assert_eq!(name_at(facts, accepted.job.key), "a");
    assert_eq!(name_at(facts, change.after), "a");
    free_attempts(pointer);

    let count_of = |query| {
        let page = attempts(query);
        if page.is_null() {
            return 0;
        }
        let count = read_code(|count| facts_attempt_page_count(Some(as_ref(page)), count));
        free_attempts(page);
        count
    };
    let partition = host.partition;
    let of_rule = read(|query, e| facts_query_attempts(partition, CLASSIFY, None, query, e));
    assert_eq!(count_of(of_rule), 4);
    let of_other = read(|query, e| facts_query_attempt_details(partition, SUMMARY, None, query, e));
    assert_eq!(count_of(of_other), 0);
    let unknown = FactsRunId { id: 99 };
    let of_unknown = read(|query, e| facts_query_run_attempts(partition, unknown, query, e));
    assert_eq!(count_of(of_unknown), 0);
    host.delete();
}

fn lineage_of(host: &Host, kind: FactsKindId, name: &str) -> *mut FactsLineage {
    let key = read(|batch, error| facts_batch_create(host.engine, batch, error));
    let batch = Some(as_mut(key));
    assert_eq!(outcome(|error| facts_batch_add(batch, kind, error)), OK);
    let batch = Some(as_mut(key));
    let set = outcome(|error| facts_batch_set_text(batch, NAME, txt(name), error));
    assert_eq!(set, OK);
    let found = read(|lineage, error| {
        facts_query_lineage(host.partition, Some(as_ref(key)), NO_CANCEL, lineage, error)
    });
    free_batch(key);
    found
}

#[test]
fn the_lineage_of_a_fact_has_all_that_it_was_made_from() {
    let host = Host::create("lineage");
    let _ = classify(&host);
    change_page(&host, "a");
    assert!(lineage_of(&host, CLASS, "b").is_null());

    let pointer = lineage_of(&host, CLASS, "a");
    let lineage = Some(as_ref(pointer));
    assert_eq!(read_code(|c| facts_lineage_fact_count(lineage, c)), 2);
    assert_eq!(read_code(|c| facts_lineage_job_count(lineage, c)), 1);
    let class = read_code(|fact| facts_get_lineage_fact(lineage, 0, fact));
    assert!(class.has_job && !class.is_manual);
    let job = read_code(|job| facts_get_lineage_job(lineage, class.job, job));
    assert_eq!(job.job.rule, CLASSIFY);
    assert_eq!(job.read_count, 1);
    let facts = read_code(|facts| facts_lineage_facts(lineage, facts));
    assert_eq!(name_at(facts, job.job.key), "a");
    let page_read = read_code(|read| facts_get_lineage_read(lineage, class.job, 0, read));
    assert_eq!(page_read.input, PAGE_INPUT);
    assert_eq!(page_read.fact_count, 1);
    let number = read_code(|fact| facts_get_lineage_read_fact(lineage, class.job, 0, 0, fact));
    let page = read_code(|fact| facts_get_lineage_fact(lineage, number, fact));
    assert!(!page.has_job);
    let set = page.fact.row_set;
    let kind = read_code(|kind| facts_row_set_kind(Some(as_ref(facts)), set, kind));
    assert_eq!(kind, PAGE);
    // The job read the page before it changed.
    let mut present = poisoned_uninit();
    let data = Some(as_ref(facts));
    let text = read_code(|t| facts_get_text(data, page.fact, TEXT, t, Some(&mut present)));
    assert_eq!(read_text(text), "first");

    assert_eq!(
        facts_get_lineage_fact(lineage, 2, Some(&mut poisoned_uninit())),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    // SAFETY: freed once.
    unsafe { facts_lineage_free(pointer) };
    // SAFETY: NULL is allowed.
    unsafe { facts_lineage_free(null_mut()) };
    host.delete();
}

#[test]
fn manual_entries_have_their_own_page() {
    let host = Host::create("manual-page");
    let changes = read(|changes, error| facts_change_set_create(host.partition, changes, error));
    let entries = host.batch(CLASS, &[("a", "mine")]);
    let added = outcome(|error| {
        let (changes, entries) = (Some(as_mut(changes)), Some(as_ref(entries)));
        facts_change_set_add_manual_entries(changes, entries, empty_txt(), error)
    });
    assert_eq!(added, OK);
    save(changes);
    free_batch(entries);

    let query =
        read(|query, error| facts_query_manual_entries(host.partition, CLASS, None, query, error));
    let pointer =
        read(|page, error| facts_query_next_manual_entries(query, 10, NO_CANCEL, page, error));
    let page = Some(as_ref(pointer));
    let count = read_code(|count| facts_manual_entry_page_count(page, count));
    assert_eq!(count, 1);
    let entry = read_code(|entry| facts_get_manual_entry(page, 0, entry));
    let facts = read_code(|facts| facts_manual_entry_page_facts(page, facts));
    assert_eq!(name_at(facts, entry.fact), "a");
    let end: *mut crate::reports::FactsManualEntryPage =
        read(|page, error| facts_query_next_manual_entries(query, 10, NO_CANCEL, page, error));
    assert!(end.is_null());
    close_query(query);
    // SAFETY: freed once.
    unsafe { facts_manual_entry_page_free(pointer) };
    host.delete();
}

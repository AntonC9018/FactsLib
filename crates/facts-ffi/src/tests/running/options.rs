//! Which jobs a frontier has, by its options.

use super::lookups::{REVIEW, add_input, build_review_schema, equals, review_input};
use super::*;
use crate::conditions::facts_input_where_input;
use crate::rules::{FactsBlockingJobs, facts_input_blocked_by};
use crate::runs::{FactsClosure, FactsDirection, FactsFailedJobs, FactsFrontierOptions};
use crate::types::combine_flags;

const DOWNSTREAM: FactsDirection = FactsDirection::FactsDownstream;
const OF_CURRENT_FACTS: u32 = 1;
const CAN_ADD_FACTS: u32 = 2;
const ALL_BLOCKING_JOBS: u32 = 15;

fn default_options() -> FactsFrontierOptions<'static> {
    FactsFrontierOptions {
        closure: None,
        blocked_by: combine_flags(OF_CURRENT_FACTS),
        failed_jobs: MaybeUninit::new(FactsFailedJobs::FactsExcludeFailedInRun),
    }
}

fn open_with(
    run: FactsRun,
    rule: FactsRuleId,
    options: &FactsFrontierOptions<'_>,
) -> Result<FactsJobCounts, (FactsErrorCode, String)> {
    let mut frontier = poisoned_uninit();
    let mut counts = poisoned_uninit();
    let opened = outcome(|error| {
        facts_frontier_open(
            run,
            rule,
            Some(options),
            NO_CANCEL,
            Some(&mut frontier),
            Some(&mut counts),
            error,
        )
    });
    if opened != OK {
        return Err(opened);
    }
    let closed = outcome(|error| facts_frontier_close(assume_init(frontier), error));
    assert_eq!(closed, OK);
    Ok(assume_init(counts))
}

fn counts_with(
    run: FactsRun,
    rule: FactsRuleId,
    options: &FactsFrontierOptions<'_>,
) -> FactsJobCounts {
    open_with(run, rule, options).expect("the options are valid")
}

fn page_keys(host: &Host, names: &[&str]) -> *mut FactsBatch {
    let pointer = read(|batch, error| facts_batch_create(host.engine, batch, error));
    let batch = as_mut(pointer);
    for name in names {
        assert_eq!(outcome(|e| facts_batch_add(Some(batch), PAGE, e)), OK);
        let set = outcome(|error| facts_batch_set_text(Some(batch), NAME, txt(name), error));
        assert_eq!(set, OK);
    }
    pointer
}

#[test]
fn a_frontier_has_only_the_jobs_of_its_closure() {
    let host = Host::create("closure-options");
    let (run, _) = host.start_run();
    for (names, direction, expected) in [
        (&["a"][..], DOWNSTREAM, 1),
        (&["a", "b"], DOWNSTREAM, 2),
        (&["unknown"], DOWNSTREAM, 0),
        (&[], DOWNSTREAM, 0),
        // No rule makes pages.
        (&["a"], FactsDirection::FactsUpstream, 0),
    ] {
        let keys = page_keys(&host, names);
        let closure = FactsClosure {
            start_keys: Some(as_ref(keys)),
            direction: MaybeUninit::new(direction),
        };
        let options = FactsFrontierOptions {
            closure: Some(&closure),
            ..default_options()
        };
        let counts = counts_with(run, CLASSIFY, &options);
        assert_eq!(counts.to_run, expected, "{names:?} {direction:?}");
        free_batch(keys);
    }
    host.delete();
}

#[test]
fn a_frontier_leaves_out_the_failed_jobs_it_is_told_to() {
    let host = Host::create("failed-options");
    let with = |run, failed_jobs| {
        let options = FactsFrontierOptions {
            failed_jobs: MaybeUninit::new(failed_jobs),
            ..default_options()
        };
        let counts = counts_with(run, CLASSIFY, &options);
        (counts.to_run, counts.failed_before)
    };
    let (run, _) = host.start_run();
    let (chunk, jobs) = claim_all(run, CLASSIFY);
    let attempt = attempt_of(jobs, 0);
    let failed = outcome(|error| facts_fail(chunk, attempt, txt("unreadable"), empty_txt(), error));
    assert_eq!(failed, OK);
    let _ = read(|counts, error| facts_chunk_finish(chunk, true, counts, error));
    free_jobs(jobs);
    // The other one was cancelled.
    assert_eq!(with(run, FactsFailedJobs::FactsExcludeFailedInRun), (0, 2));
    assert_eq!(with(run, FactsFailedJobs::FactsExcludeAllFailed), (0, 2));
    assert_eq!(with(run, FactsFailedJobs::FactsIncludeFailed), (2, 0));
    assert_eq!(outcome(|error| facts_run_finish(run, error)), OK);
    assert_eq!(outcome(|error| facts_run_close(run, error)), OK);

    let (run, _) = host.start_run();
    assert_eq!(with(run, FactsFailedJobs::FactsExcludeFailedInRun), (2, 0));
    assert_eq!(with(run, FactsFailedJobs::FactsExcludeAllFailed), (1, 1));
    host.delete();
}

/// `review` looks up the class of its page.
fn schema_with_lookup_of_class() -> (*mut FactsSchema, FactsInputId) {
    let pointer = build_review_schema();
    let schema = as_mut(pointer);
    let class = add_input(schema, "Class", CLASS, FactsInputRole::FactsLookup);
    let same_page = outcome(|error| {
        let condition = equals(class, NAME);
        facts_input_where_input(Some(schema), Some(&condition), review_input(0), NAME, error)
    });
    assert_eq!(same_page, OK);
    (pointer, class)
}

#[test]
fn a_frontier_and_a_lookup_tell_which_jobs_block() {
    let (schema, _) = schema_with_lookup_of_class();
    let host = Host::create_with("blocking-options", schema);
    let (run, _) = host.start_run();
    for (flags, to_run, blocked) in [
        (0, 2, 0),
        (OF_CURRENT_FACTS, 2, 0),
        (CAN_ADD_FACTS, 0, 2),
        (ALL_BLOCKING_JOBS, 0, 2),
    ] {
        let options = FactsFrontierOptions {
            blocked_by: combine_flags(flags),
            ..default_options()
        };
        let counts = counts_with(run, REVIEW, &options);
        assert_eq!(
            (counts.to_run, counts.blocked),
            (to_run, blocked),
            "{flags}"
        );
    }
    host.delete();

    let (schema, class) = schema_with_lookup_of_class();
    for flags in [0, CAN_ADD_FACTS] {
        let declared = outcome(|error| {
            facts_input_blocked_by(Some(as_mut(schema)), class, combine_flags(flags), error)
        });
        assert_eq!(declared, OK);
    }
    let host = Host::create_with("blocking-lookup", schema);
    let (run, _) = host.start_run();
    let options = FactsFrontierOptions {
        blocked_by: combine_flags(0),
        ..default_options()
    };
    let counts = counts_with(run, REVIEW, &options);
    assert_eq!((counts.to_run, counts.blocked), (0, 2));
    host.delete();
}

#[test]
fn unknown_options_are_refused() {
    const INVALID: FactsErrorCode = FactsErrorCode::FactsErrorInvalidArgument;
    let unknown_flag = ALL_BLOCKING_JOBS + 1;

    let (schema, class) = schema_with_lookup_of_class();
    let declare = |input, flags: MaybeUninit<FactsBlockingJobs>| {
        outcome(|error| facts_input_blocked_by(Some(as_mut(schema)), input, flags, error)).0
    };
    assert_eq!(declare(class, combine_flags(unknown_flag)), INVALID);
    assert_eq!(
        declare(review_input(0), combine_flags(CAN_ADD_FACTS)),
        FactsErrorCode::FactsErrorInvalidDeclaration
    );

    let host = Host::create_with("unknown-options", schema);
    let (run, _) = host.start_run();
    let keys = page_keys(&host, &["a"]);
    let facts = host.batch(PAGE, &[("a", "first")]);
    let closure = |start_keys: Option<*mut FactsBatch>, direction| FactsClosure {
        start_keys: start_keys.map(|keys| as_ref(keys)),
        direction,
    };
    let downstream = MaybeUninit::new(DOWNSTREAM);
    for (closure, expected) in [
        (closure(None, downstream), INVALID),
        (closure(Some(keys), unknown_enum()), INVALID),
        // It has more than keys.
        (
            closure(Some(facts), downstream),
            FactsErrorCode::FactsErrorInvalidValue,
        ),
    ] {
        let options = FactsFrontierOptions {
            closure: Some(&closure),
            ..default_options()
        };
        let refused = open_with(run, REVIEW, &options).expect_err("it is invalid");
        assert_eq!(refused.0, expected, "{}", refused.1);
    }
    for options in [
        FactsFrontierOptions {
            blocked_by: combine_flags(unknown_flag),
            ..default_options()
        },
        FactsFrontierOptions {
            failed_jobs: unknown_enum(),
            ..default_options()
        },
    ] {
        let refused = open_with(run, REVIEW, &options).expect_err("it is unknown");
        assert_eq!(refused.0, INVALID);
    }
    free_batch(keys);
    free_batch(facts);
    host.delete();
}

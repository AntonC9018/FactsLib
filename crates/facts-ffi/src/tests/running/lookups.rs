//! Declaring lookups, and reading what they find.

use super::*;
use crate::conditions::{
    FactsComparison, FactsCondition, FactsMatch, FactsMatchBlocks, FactsMatchCondition,
    FactsMatchNullCheck, facts_input_match, facts_input_where_earlier_missing,
    facts_input_where_fingerprint, facts_input_where_hash, facts_input_where_input,
    facts_input_where_integer, facts_input_where_missing, facts_input_where_text,
    facts_input_where_timestamp,
};
use crate::rules::{FactsBlockedIf, FactsPickOrder, facts_input_blocked_if, facts_input_pick};

pub(super) const REVIEW: FactsRuleId = FactsRuleId { number: 2 };
const TYPED: FactsKindId = FactsKindId { number: 3 };
const NUMBER: FactsPropertyId = FactsPropertyId { number: 0 };
const TIME: FactsPropertyId = FactsPropertyId { number: 1 };
const PRIVATE: FactsPropertyId = FactsPropertyId { number: 2 };
const LONG: FactsPropertyId = FactsPropertyId { number: 3 };

const INVALID: FactsErrorCode = FactsErrorCode::FactsErrorInvalidArgument;
const BAD_DECLARATION: FactsErrorCode = FactsErrorCode::FactsErrorInvalidDeclaration;
const HASH: FactsHash = FactsHash { bytes: [7; 32] };

/// Adds the kind `typed`, and the rule `review` with a page as its anchor.
pub(super) fn build_review_schema() -> *mut FactsSchema {
    let pointer = build_schema();
    let schema = as_mut(pointer);
    let typed = read(|kind, error| facts_schema_add_kind(Some(schema), txt("typed"), kind, error));
    assert_eq!(typed, TYPED);
    let value = FactsKeep::FactsKeepValue;
    add_prop(schema, typed, "number", FactsType::FactsInteger, value, KEY);
    add_prop(schema, typed, "time", FactsType::FactsTimestamp, value, 0);
    let (text, hash) = (FactsType::FactsText, FactsKeep::FactsKeepHash);
    add_prop(schema, typed, "private", text, hash, 0);
    let fingerprint = FactsKeep::FactsKeepFingerprint;
    add_prop(schema, typed, "long", text, fingerprint, 0);

    let rule = read(|id, error| {
        facts_schema_add_rule(Some(schema), Some(&rule_named("review")), id, error)
    });
    assert_eq!(rule, REVIEW);
    let one = MaybeUninit::new(FactsCardinality::FactsOne);
    let added = outcome(|error| facts_rule_add_output(Some(schema), rule, TYPED, one, error));
    assert_eq!(added, OK);
    add_input(schema, "Page", PAGE, FactsInputRole::FactsAnchor);
    pointer
}

pub(super) fn add_input(
    schema: &mut FactsSchema,
    name: &str,
    kind: FactsKindId,
    role: FactsInputRole,
) -> FactsInputId {
    let declaration = FactsInputDeclaration {
        name: txt(name),
        kind,
        role: MaybeUninit::new(role),
    };
    read(|id, error| facts_rule_add_input(Some(schema), REVIEW, Some(&declaration), id, error))
}

const EQUAL: FactsComparison = FactsComparison::FactsEqual;
const NOT_EQUAL: FactsComparison = FactsComparison::FactsNotEqual;

fn compares(
    input: FactsInputId,
    property: FactsPropertyId,
    comparison: FactsComparison,
) -> FactsCondition {
    FactsCondition {
        input,
        property,
        comparison: MaybeUninit::new(comparison),
    }
}

pub(super) fn equals(input: FactsInputId, property: FactsPropertyId) -> FactsCondition {
    compares(input, property, EQUAL)
}

pub(super) fn review_input(number: u32) -> FactsInputId {
    FactsInputId {
        rule: REVIEW,
        number,
    }
}

#[test]
fn a_job_reads_what_its_lookups_find() {
    let pointer = build_review_schema();
    let schema = as_mut(pointer);
    let page = review_input(0);
    let named = add_input(schema, "Named", PAGE, FactsInputRole::FactsLookup);
    let same = add_input(schema, "Same", PAGE, FactsInputRole::FactsLookup);
    let declared = [
        outcome(|e| facts_input_where_text(Some(schema), Some(&equals(named, NAME)), txt("a"), e)),
        outcome(|e| {
            facts_input_where_input(Some(schema), Some(&equals(named, NAME)), page, NAME, e)
        }),
        outcome(|e| {
            facts_input_where_input(Some(schema), Some(&equals(same, TEXT)), page, TEXT, e)
        }),
    ];
    assert_eq!(declared, [OK, OK, OK]);
    let missing = MaybeUninit::new(FactsBlockedIf::FactsBlockedIfMissing);
    let required = outcome(|e| facts_input_blocked_if(Some(schema), same, missing, e));
    assert_eq!(required, OK);

    let host = Host::create_with("ffi-lookups", pointer);
    let (run, _) = host.start_run();
    let (_, jobs) = claim_all(run, REVIEW);
    let claimed = Some(as_ref(jobs));
    // Page `a` finds itself in both lookups, and `b` only in the second.
    for (job, input, count) in [(0, named, 1), (0, same, 1), (1, named, 0), (1, same, 1)] {
        assert_eq!(
            read_code(|out| facts_input_count(claimed, job, input, out)),
            count
        );
    }
    let mut row = poisoned_uninit();
    assert_eq!(
        facts_input_row(claimed, 1, named, 0, Some(&mut row)),
        INVALID
    );
    let row = read_code(|row| facts_input_row(claimed, 1, same, 0, row));
    let mut present = poisoned_uninit();
    let facts = Some(as_ref(facts_of(jobs)));
    let name = read_code(|name| facts_get_text(facts, row, NAME, name, Some(&mut present)));
    assert_eq!(read_text(name), "b");
    free_jobs(jobs);
    host.delete();
}

#[test]
fn jobs_that_find_several_facts_are_counted() {
    let pointer = build_review_schema();
    add_input(as_mut(pointer), "Any", PAGE, FactsInputRole::FactsLookup);
    let host = Host::create_with("ffi-several", pointer);
    let (run, _) = host.start_run();
    let (frontier, counts) = open_frontier(run, REVIEW);
    assert_eq!((counts.to_run, counts.several_found), (0, 2));
    let (chunk, jobs) = claim(frontier, 10);
    assert_eq!(chunk.id, 0);
    assert!(jobs.is_null());
    host.delete();
}

#[test]
fn a_condition_needs_a_value_of_its_property() {
    let pointer = build_review_schema();
    let schema = as_mut(pointer);
    let lookup = add_input(schema, "Typed", TYPED, FactsInputRole::FactsLookup);
    let time = FactsTimestamp { ticks: 5 };
    let mut check = |input, property, expected: [FactsErrorCode; 5]| {
        let results = [
            outcome(|e| {
                facts_input_where_integer(Some(schema), Some(&equals(input, property)), 5, e)
            }),
            outcome(|e| {
                facts_input_where_timestamp(Some(schema), Some(&equals(input, property)), time, e)
            }),
            outcome(|e| {
                facts_input_where_text(Some(schema), Some(&equals(input, property)), txt("x"), e)
            }),
            outcome(|e| {
                facts_input_where_hash(Some(schema), Some(&equals(input, property)), Some(&HASH), e)
            }),
            outcome(|e| {
                facts_input_where_fingerprint(
                    Some(schema),
                    Some(&equals(input, property)),
                    txt("x"),
                    e,
                )
            }),
        ];
        assert_eq!(results.map(|result| result.0), expected);
    };
    let ok = FactsErrorCode::FactsOk;
    check(lookup, NUMBER, [ok, INVALID, INVALID, INVALID, INVALID]);
    check(lookup, TIME, [INVALID, ok, INVALID, INVALID, INVALID]);
    check(lookup, PRIVATE, [INVALID, INVALID, INVALID, ok, INVALID]);
    check(lookup, LONG, [INVALID, INVALID, INVALID, INVALID, ok]);
    let unknown = FactsPropertyId { number: 9 };
    check(lookup, unknown, [INVALID; 5]);
    check(review_input(9), NUMBER, [BAD_DECLARATION; 5]);
    free_schema(pointer);
}

#[test]
fn wrong_declarations_of_lookups_are_refused() {
    let pointer = build_review_schema();
    let schema = as_mut(pointer);
    let page = review_input(0);
    let lookup = add_input(schema, "Typed", TYPED, FactsInputRole::FactsLookup);
    let max = MaybeUninit::new(FactsPickOrder::FactsPickMax);
    let missing = MaybeUninit::new(FactsBlockedIf::FactsBlockedIfMissing);
    let picked = outcome(|e| facts_input_pick(Some(schema), lookup, max, TIME, e));
    assert_eq!(picked, OK);

    let refused = [
        outcome(|e| facts_input_pick(Some(schema), lookup, max, TIME, e)),
        outcome(|e| facts_input_pick(Some(schema), lookup, max, LONG, e)),
        outcome(|e| facts_input_pick(Some(schema), page, max, NAME, e)),
        outcome(|e| facts_input_blocked_if(Some(schema), page, missing, e)),
        outcome(|e| facts_input_where_text(Some(schema), Some(&equals(page, NAME)), txt("a"), e)),
        // Another type, an input of another rule, and one that is not earlier.
        outcome(|e| {
            facts_input_where_input(Some(schema), Some(&equals(lookup, NUMBER)), page, NAME, e)
        }),
        outcome(|e| {
            facts_input_where_input(
                Some(schema),
                Some(&equals(lookup, LONG)),
                PAGE_INPUT,
                NAME,
                e,
            )
        }),
        outcome(|e| {
            facts_input_where_input(Some(schema), Some(&equals(lookup, LONG)), lookup, LONG, e)
        }),
    ];
    for result in refused {
        assert_eq!(result.0, BAD_DECLARATION, "{}", result.1);
    }
    let unknown = [
        outcome(|e| facts_input_pick(Some(schema), lookup, unknown_enum(), NUMBER, e)),
        outcome(|e| facts_input_blocked_if(Some(schema), lookup, unknown_enum(), e)),
    ];
    for result in unknown {
        assert_eq!(result.0, INVALID);
    }
    free_schema(pointer);
}

/// Reads the names of the pages that a job reads for an input.
fn names_read(jobs: *const FactsClaimedJobs, job: u32, input: FactsInputId) -> Vec<String> {
    let claimed = Some(as_ref(jobs));
    let facts = Some(as_ref(facts_of(jobs)));
    let count = read_code(|count| facts_input_count(claimed, job, input, count));
    (0..count)
        .map(|index| {
            let row = read_code(|row| facts_input_row(claimed, job, input, index, row));
            let mut present = poisoned_uninit();
            let name = read_code(|name| facts_get_text(facts, row, NAME, name, Some(&mut present)));
            read_text(name).to_owned()
        })
        .collect()
}

/// Matches pages whose names equal those of `set`.
fn match_names(
    schema: &mut FactsSchema,
    input: FactsInputId,
    set: FactsInputId,
    blocks: MaybeUninit<FactsMatchBlocks>,
) -> (FactsErrorCode, String) {
    let conditions = [FactsMatchCondition {
        property: NAME,
        comparison: MaybeUninit::new(EQUAL),
        set_property: NAME,
    }];
    let matched = FactsMatch {
        set,
        conditions: conditions.as_ptr(),
        condition_count: conditions.len(),
        null_checks: null(),
        null_check_count: 0,
        blocks,
    };
    // SAFETY: the lists live until the call returns.
    outcome(|e| unsafe { facts_input_match(Some(schema), input, Some(&matched), e) })
}

#[test]
fn a_job_reads_the_facts_of_its_sets() {
    let pointer = build_review_schema();
    let schema = as_mut(pointer);
    let page = review_input(0);
    let others = add_input(schema, "Others", PAGE, FactsInputRole::FactsLookupSet);
    let matched = add_input(schema, "Matched", PAGE, FactsInputRole::FactsLookupSet);
    let not_named = compares(others, NAME, NOT_EQUAL);
    let empty = MaybeUninit::new(FactsBlockedIf::FactsBlockedIfEmpty);
    let if_unmatched = MaybeUninit::new(FactsMatchBlocks::FactsMatchBlocksIfUnmatched);
    let declared = [
        outcome(|e| facts_input_where_input(Some(schema), Some(&not_named), page, NAME, e)),
        outcome(|e| facts_input_blocked_if(Some(schema), others, empty, e)),
        match_names(schema, matched, others, if_unmatched),
    ];
    assert_eq!(
        declared.map(|result| result.0),
        [FactsErrorCode::FactsOk; 3]
    );

    let host = Host::create_with("ffi-sets", pointer);
    let (run, _) = host.start_run();
    let (_, jobs) = claim_all(run, REVIEW);
    let count = read_code(|count| facts_claimed_jobs_count(Some(as_ref(jobs)), count));
    let anchors: Vec<String> = (0..count)
        .flat_map(|job| names_read(jobs, job, page))
        .collect();
    for (job, name) in (0..).zip(&anchors) {
        let mut expected = anchors.clone();
        expected.retain(|other| other != name);
        for input in [others, matched] {
            let mut read = names_read(jobs, job, input);
            read.sort_unstable();
            assert_eq!(read, expected);
        }
        let len = u32::try_from(expected.len()).unwrap_or(u32::MAX);
        let mut row = poisoned_uninit();
        let code = facts_input_row(Some(as_ref(jobs)), job, others, len, Some(&mut row));
        assert_eq!(code, INVALID);
    }
    assert!(anchors.len() > 1);
    free_jobs(jobs);
    host.delete();
}

#[test]
fn wrong_declarations_of_sets_are_refused() {
    let pointer = build_review_schema();
    let schema = as_mut(pointer);
    let page = review_input(0);
    let set = add_input(schema, "Set", PAGE, FactsInputRole::FactsLookupSet);
    let last = add_input(schema, "Last", PAGE, FactsInputRole::FactsLookupSet);
    let max = MaybeUninit::new(FactsPickOrder::FactsPickMax);
    let missing = MaybeUninit::new(FactsBlockedIf::FactsBlockedIfMissing);
    let empty = MaybeUninit::new(FactsBlockedIf::FactsBlockedIfEmpty);
    let never = MaybeUninit::new(FactsMatchBlocks::FactsMatchBlocksNever);
    let equal = MaybeUninit::new(EQUAL);
    let no_conditions = FactsMatch {
        set,
        conditions: null(),
        condition_count: 0,
        null_checks: null(),
        null_check_count: 0,
        blocks: never,
    };
    let refused = [
        outcome(|e| facts_input_pick(Some(schema), set, max, NAME, e)),
        outcome(|e| facts_input_blocked_if(Some(schema), set, missing, e)),
        outcome(|e| facts_input_blocked_if(Some(schema), page, empty, e)),
        outcome(|e| facts_input_where_input(Some(schema), Some(&equals(last, NAME)), set, NAME, e)),
        // Names always have a value.
        outcome(|e| facts_input_where_missing(Some(schema), Some(&equals(last, NAME)), e)),
        outcome(|e| facts_input_where_earlier_missing(Some(schema), last, page, NAME, equal, e)),
        match_names(schema, last, page, never),
        match_names(schema, page, set, never),
        match_names(schema, last, PAGE_INPUT, never),
        // SAFETY: there are no lists.
        outcome(|e| unsafe { facts_input_match(Some(schema), last, Some(&no_conditions), e) }),
    ];
    for result in refused {
        assert_eq!(result.0, BAD_DECLARATION, "{}", result.1);
    }

    let null_list = FactsMatch {
        condition_count: 1,
        ..no_conditions
    };
    let unknown = FactsCondition {
        input: last,
        property: NAME,
        comparison: unknown_enum(),
    };
    let check = [FactsMatchNullCheck {
        set_property: NAME,
        comparison: unknown_enum(),
    }];
    let unknown_check = FactsMatch {
        null_checks: check.as_ptr(),
        null_check_count: 1,
        ..no_conditions
    };
    let invalid = [
        match_names(schema, last, set, unknown_enum()),
        outcome(|e| facts_input_where_missing(Some(schema), Some(&unknown), e)),
        outcome(|e| facts_input_where_missing(Some(schema), None, e)),
        // SAFETY: a list that is NULL is refused, and the other one lives until the call returns.
        outcome(|e| unsafe { facts_input_match(Some(schema), last, Some(&null_list), e) }),
        // SAFETY: as above.
        outcome(|e| unsafe { facts_input_match(Some(schema), last, Some(&unknown_check), e) }),
        // SAFETY: as above.
        outcome(|e| unsafe { facts_input_match(Some(schema), last, None, e) }),
    ];
    for result in invalid {
        assert_eq!(result.0, INVALID, "{}", result.1);
    }
    free_schema(pointer);
}

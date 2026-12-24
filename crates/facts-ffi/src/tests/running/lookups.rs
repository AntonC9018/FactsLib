//! Declaring lookups, and reading what they find.

use super::*;
use crate::rules::{
    FactsBlockedIf, FactsPickOrder, facts_input_blocked_if, facts_input_pick,
    facts_input_where_fingerprint, facts_input_where_hash, facts_input_where_input,
    facts_input_where_integer, facts_input_where_text, facts_input_where_timestamp,
};

const REVIEW: FactsRuleId = FactsRuleId { number: 2 };
const TYPED: FactsKindId = FactsKindId { number: 3 };
const NUMBER: FactsPropertyId = FactsPropertyId { number: 0 };
const TIME: FactsPropertyId = FactsPropertyId { number: 1 };
const PRIVATE: FactsPropertyId = FactsPropertyId { number: 2 };
const LONG: FactsPropertyId = FactsPropertyId { number: 3 };

const INVALID: FactsErrorCode = FactsErrorCode::FactsErrorInvalidArgument;
const BAD_DECLARATION: FactsErrorCode = FactsErrorCode::FactsErrorInvalidDeclaration;
const HASH: FactsHash = FactsHash { bytes: [7; 32] };

/// Adds the kind `typed`, and the rule `review` with a page as its anchor.
fn build_review_schema() -> *mut FactsSchema {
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

fn add_input(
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

fn review_input(number: u32) -> FactsInputId {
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
        outcome(|e| facts_input_where_text(Some(schema), named, NAME, txt("a"), e)),
        outcome(|e| facts_input_where_input(Some(schema), named, NAME, page, NAME, e)),
        outcome(|e| facts_input_where_input(Some(schema), same, TEXT, page, TEXT, e)),
    ];
    assert_eq!(declared, [OK, OK, OK]);
    let missing = MaybeUninit::new(FactsBlockedIf::FactsBlockedIfMissing);
    let required = outcome(|e| facts_input_blocked_if(Some(schema), same, missing, e));
    assert_eq!(required, OK);

    let host = Host::create_with("ffi-lookups", pointer);
    let (run, _) = host.start_run();
    let (_, data) = claim_all(run, REVIEW);
    let facts = Some(as_ref(data));
    // Page `a` finds itself in both lookups, and `b` only in the second.
    for (job, input, count) in [(0, named, 1), (0, same, 1), (1, named, 0), (1, same, 1)] {
        assert_eq!(
            read_code(|out| facts_input_count(facts, job, input, out)),
            count
        );
    }
    let mut row = poisoned_uninit();
    assert_eq!(facts_input_row(facts, 1, named, 0, Some(&mut row)), INVALID);
    let row = read_code(|row| facts_input_row(facts, 1, same, 0, row));
    let mut present = poisoned_uninit();
    let name = read_code(|name| facts_get_text(facts, row, NAME, name, Some(&mut present)));
    assert_eq!(read_text(name), "b");
    free_data(data);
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
    let (chunk, data) = claim(frontier, 10);
    assert_eq!(chunk.id, 0);
    assert!(data.is_null());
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
            outcome(|e| facts_input_where_integer(Some(schema), input, property, 5, e)),
            outcome(|e| facts_input_where_timestamp(Some(schema), input, property, time, e)),
            outcome(|e| facts_input_where_text(Some(schema), input, property, txt("x"), e)),
            outcome(|e| facts_input_where_hash(Some(schema), input, property, Some(&HASH), e)),
            outcome(|e| facts_input_where_fingerprint(Some(schema), input, property, txt("x"), e)),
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
        outcome(|e| facts_input_where_text(Some(schema), page, NAME, txt("a"), e)),
        // Another type, an input of another rule, and one that is not earlier.
        outcome(|e| facts_input_where_input(Some(schema), lookup, NUMBER, page, NAME, e)),
        outcome(|e| facts_input_where_input(Some(schema), lookup, LONG, PAGE_INPUT, NAME, e)),
        outcome(|e| facts_input_where_input(Some(schema), lookup, LONG, lookup, LONG, e)),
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

//! Lookups that find a set of facts, and their matches.

use facts_core::{
    Comparison, Condition, Match, MatchBlocks, MatchCondition, NullCheck, SearchedValue,
};

use super::lookups::{
    AT, GRADE, KEY, NOTE, OTHER, PACKAGE, Row, STUDENT, STUDENT_INPUT, SUBMISSION, equals_input,
    kinds, row,
};
use super::*;

const GATHER: RuleId = RuleId(0);
const SUBMISSIONS: InputId = InputId(1);
const GRADES: InputId = InputId(2);

fn compare(
    property: PropertyId,
    comparison: Comparison,
    set_property: PropertyId,
) -> MatchCondition {
    MatchCondition {
        property,
        comparison,
        set_property,
    }
}

/// The grades of the submissions: each names its submission.
fn of_submissions(blocks: MatchBlocks) -> Match {
    Match {
        set: SUBMISSIONS,
        conditions: vec![compare(OTHER, Comparison::Equal, KEY)],
        null_checks: Vec::new(),
        blocks,
    }
}

/// `gather` reads a student, all submissions, and the grades that belong to these by `matches`.
fn unrelated(matches: Vec<Match>) -> Result<Schema, Box<dyn Error>> {
    let mut schema = kinds()?;
    let gather = schema.add_rule("gather", 1)?;
    schema.add_output(gather, PACKAGE, Cardinality::One)?;
    schema.add_anchor(gather, "Student", STUDENT)?;
    schema.add_lookup_set(gather, "Submissions", SUBMISSION)?;
    let grades = schema.add_lookup_set(gather, "Grades", GRADE)?;
    for matched in matches {
        schema.add_match(gather, grades, matched)?;
    }
    Ok(schema)
}

/// Like [`unrelated`], but a student has only their own submissions.
fn schema(matches: Vec<Match>) -> Result<Schema, Box<dyn Error>> {
    let mut schema = unrelated(matches)?;
    schema.add_condition(GATHER, SUBMISSIONS, equals_input(OTHER, STUDENT_INPUT, KEY))?;
    Ok(schema)
}

/// Compares the names that a submission and a grade have besides their keys.
fn by_other(blocks: MatchBlocks) -> Match {
    Match {
        conditions: vec![compare(OTHER, Comparison::Equal, OTHER)],
        ..of_submissions(blocks)
    }
}

impl Fixture {
    fn with_match(matched: Match) -> Result<Self, Box<dyn Error>> {
        Self::with_schema(schema(vec![matched])?)
    }

    /// Runs `gather` for all students that must run. Returns the keys of what each read.
    fn gather(&mut self, run: RunId) -> Result<Vec<String>, Box<dyn Error>> {
        let Some(mut chunk) = self.claim(run, GATHER)? else {
            return Ok(Vec::new());
        };
        let read = read_by_each(&chunk)?;
        for (name, attempt) in named_attempts(&chunk)? {
            chunk.complete(attempt, &self.rows(PACKAGE, &[row(&name, "")])?)?;
        }
        assert_eq!(
            self.finish(&mut chunk)?,
            accepted(u32::try_from(read.len())?)
        );
        Ok(read)
    }

    /// Whether the only student is blocked.
    fn is_blocked(&mut self, run: RunId) -> Result<bool, EngineError> {
        Ok(self.counts(run, GATHER)?.blocked == 1)
    }
}

/// The keys of the facts that a job read, in the order in which it got them.
fn keys(chunk: &Chunk, job: usize, input: InputId) -> Result<Vec<String>, Box<dyn Error>> {
    let facts = chunk.input_facts(input).ok_or("no input")?;
    let rows = chunk.input_rows(job, input);
    rows.iter().map(|&row| text(facts, row, KEY)).collect()
}

/// What each job read, such as `ion: 1 2 | a b`: its submissions, then its grades.
fn read_by_each(chunk: &Chunk) -> Result<Vec<String>, Box<dyn Error>> {
    (0..chunk.jobs().len())
        .map(|job| {
            let mut read = [STUDENT_INPUT, SUBMISSIONS, GRADES]
                .map(|input| keys(chunk, job, input))
                .into_iter()
                .collect::<Result<Vec<_>, _>>()?;
            for keys in &mut read {
                keys.sort_unstable();
            }
            let read: Vec<String> = read.iter().map(|keys| keys.join(" ")).collect();
            Ok(read.join(" | "))
        })
        .collect()
}

#[test]
fn a_job_reads_all_facts_of_its_sets() -> TestResult {
    let mut test = Fixture::with_match(of_submissions(MatchBlocks::Never))?;
    test.record_rows(STUDENT, &[row("ion", ""), row("ana", ""), row("dan", "")])?;
    test.record_rows(
        SUBMISSION,
        &[row("1", "ion"), row("2", "ana"), row("3", "ion")],
    )?;
    test.record_rows(
        GRADE,
        &[row("a", "1"), row("b", "3"), row("c", "3"), row("d", "?")],
    )?;
    let run = test.start()?;
    assert_eq!(
        test.gather(run)?,
        ["ion | 1 3 | a b c", "ana | 2 | ", "dan |  | "]
    );
    assert_eq!(test.counts(run, GATHER)?.up_to_date, 3);
    Ok(())
}

#[test]
fn jobs_share_the_facts_of_the_same_set() -> TestResult {
    let mut test = Fixture::with_schema(schema(Vec::new())?)?;
    test.record_rows(STUDENT, &[row("ion", ""), row("ana", "")])?;
    test.record_rows(GRADE, &[row("a", ""), row("b", "")])?;
    let run = test.start()?;
    let chunk = test.require_claim(run, GATHER)?;
    assert_eq!(chunk.input_facts(GRADES).ok_or("no input")?.len(), 2);
    assert_eq!(read_by_each(&chunk)?, ["ion |  | a b", "ana |  | a b"]);
    assert_eq!(chunk.input_rows(2, GRADES), []);
    assert_eq!(chunk.input_rows(0, InputId(9)), []);
    Ok(())
}

#[test]
fn a_job_is_stale_when_its_set_changes() -> TestResult {
    let mut schema = schema(vec![of_submissions(MatchBlocks::Never)])?;
    schema.invalidate_when_any_of_these_change(GATHER, GRADES, &[NOTE])?;
    let mut test = Fixture::with_schema(schema)?;
    let grade = |key, note, at| Row {
        note,
        at: Some(at),
        ..row(key, "1")
    };
    test.record_rows(STUDENT, &[row("ion", "")])?;
    test.record_rows(SUBMISSION, &[row("1", "ion"), row("2", "ana")])?;
    let run = test.start()?;
    assert_eq!(test.gather(run)?, ["ion | 1 | "]);

    test.record_rows(GRADE, &[grade("a", "", 0), row("x", "2")])?;
    assert_eq!(test.gather(run)?, ["ion | 1 | a"]);
    test.record_rows(GRADE, &[grade("b", "", 0)])?;
    assert_eq!(test.gather(run)?, ["ion | 1 | a b"]);
    // Neither a fact of others nor what the job does not depend on matters.
    test.record_rows(GRADE, &[row("y", "2"), grade("a", "", 5)])?;
    assert_eq!(test.counts(run, GATHER)?.up_to_date, 1);
    test.record_rows(GRADE, &[grade("a", "new", 5)])?;
    assert_eq!(test.gather(run)?, ["ion | 1 | a b"]);
    // One fact leaves and another comes.
    test.record_rows(GRADE, &[row("a", "2"), row("y", "1")])?;
    assert_eq!(test.gather(run)?, ["ion | 1 | b y"]);
    test.retract(GRADE, "b")?;
    test.retract(GRADE, "y")?;
    assert_eq!(test.gather(run)?, ["ion | 1 | "]);
    assert_eq!(test.counts(run, GATHER)?.up_to_date, 1);
    Ok(())
}

#[test]
fn what_a_match_compares_counts_even_if_it_is_not_declared() -> TestResult {
    let mut schema = schema(vec![Match {
        null_checks: vec![NullCheck {
            property: AT,
            is_null: true,
        }],
        ..of_submissions(MatchBlocks::Never)
    }])?;
    schema.invalidate_only_by_existence(GATHER, SUBMISSIONS)?;
    let mut test = Fixture::with_schema(schema)?;
    test.record_rows(STUDENT, &[row("ion", "")])?;
    test.record_rows(SUBMISSION, &[row("1", "ion")])?;
    let run = test.start()?;
    assert_eq!(test.gather(run)?, ["ion | 1 | "]);
    let noted = Row {
        note: "new",
        ..row("1", "ion")
    };
    test.record_rows(SUBMISSION, &[noted])?;
    assert_eq!(test.counts(run, GATHER)?.up_to_date, 1);
    // There is no grade, so what the check decides changes nothing yet.
    let checked = Row {
        at: Some(1),
        ..row("1", "ion")
    };
    test.record_rows(SUBMISSION, &[checked])?;
    assert_eq!(test.gather(run)?, ["ion | 1 | "]);
    Ok(())
}

#[test]
fn a_match_compares_each_fact_of_the_set_alone() -> TestResult {
    let both = |first, second| {
        let conditions = vec![compare(OTHER, first, OTHER), compare(NOTE, second, NOTE)];
        Match {
            conditions,
            ..of_submissions(MatchBlocks::Never)
        }
    };
    let check = |is_null| Match {
        conditions: vec![compare(NOTE, Comparison::Equal, NOTE)],
        null_checks: vec![NullCheck {
            property: AT,
            is_null,
        }],
        ..of_submissions(MatchBlocks::Never)
    };
    let one = |property| Match {
        conditions: vec![compare(property, Comparison::Equal, property)],
        ..of_submissions(MatchBlocks::Never)
    };
    let (equal, not_equal) = (Comparison::Equal, Comparison::NotEqual);
    for (matches, expected) in [
        (vec![both(equal, equal)], "x-a y-b"),
        // Each match can be met by another fact of the set.
        (vec![one(OTHER), one(NOTE)], "x-a x-b y-b"),
        (vec![both(equal, not_equal)], "x-b x-c"),
        (vec![both(not_equal, equal)], "null-a x-b"),
        (vec![check(true)], "x-b y-b"),
        (vec![check(false)], "null-a x-a"),
    ] {
        let mut test = Fixture::with_schema(unrelated(matches.clone())?)?;
        let with_note = |key, other, note, at| Row {
            other,
            note,
            at,
            ..row(key, "")
        };
        test.record_rows(STUDENT, &[row("ion", "")])?;
        test.record_rows(
            SUBMISSION,
            &[
                with_note("1", Some("x"), "a", Some(1)),
                with_note("2", Some("y"), "b", None),
            ],
        )?;
        test.record_rows(
            GRADE,
            &[
                with_note("x-a", Some("x"), "a", None),
                with_note("x-b", Some("x"), "b", None),
                with_note("x-c", Some("x"), "c", None),
                with_note("y-b", Some("y"), "b", None),
                with_note("null-a", None, "a", None),
            ],
        )?;
        let run = test.start()?;
        let read = test.gather(run)?;
        assert_eq!(read, [format!("ion | 1 2 | {expected}")], "{matches:?}");
    }
    Ok(())
}

/// What the facts of a kind have besides their keys.
type Others = &'static [Option<&'static str>];

#[test]
fn a_match_blocks_while_a_fact_of_its_set_is_unmatched() -> TestResult {
    let sets: [(Others, Others, bool, bool); 6] = [
        (&[], &[], false, false),
        (&[Some("x")], &[Some("y")], true, true),
        (&[Some("x")], &[Some("x"), Some("y")], false, false),
        (&[Some("x"), Some("y")], &[Some("x")], true, true),
        // Null equals null, but such a fact never counts as matched.
        (&[None], &[], false, true),
        (&[None], &[None], false, true),
    ];
    for (set, grades, if_unmatched, if_null_or_unmatched) in sets {
        for (blocks, expected) in [
            (MatchBlocks::Never, false),
            (MatchBlocks::IfUnmatched, if_unmatched),
            (MatchBlocks::IfNullOrUnmatched, if_null_or_unmatched),
        ] {
            let mut test = Fixture::with_schema(unrelated(vec![by_other(blocks)])?)?;
            test.record_rows(STUDENT, &[row("ion", "")])?;
            for (kind, others) in [(SUBMISSION, set), (GRADE, grades)] {
                let names: Vec<String> = (0..others.len()).map(|it| it.to_string()).collect();
                let rows: Vec<Row<'_>> = names
                    .iter()
                    .zip(others)
                    .map(|(name, &other)| Row {
                        other,
                        ..row(name, "")
                    })
                    .collect();
                test.record_rows(kind, &rows)?;
            }
            let run = test.start()?;
            assert_eq!(
                test.is_blocked(run)?,
                expected,
                "{set:?} {grades:?} {blocks:?}"
            );
            assert_eq!(test.gather(run)?.len(), usize::from(!expected));
        }
    }
    Ok(())
}

#[test]
fn a_fact_that_another_match_leaves_out_matches_nothing() -> TestResult {
    let by_note = Match {
        conditions: vec![compare(NOTE, Comparison::Equal, NOTE)],
        ..by_other(MatchBlocks::Never)
    };
    let mut test = Fixture::with_schema(unrelated(vec![
        by_other(MatchBlocks::IfUnmatched),
        by_note,
    ])?)?;
    test.record_rows(STUDENT, &[row("ion", "")])?;
    test.record_rows(SUBMISSION, &[row("1", "x")])?;
    let noted = |note| Row {
        note,
        ..row("a", "x")
    };
    test.record_rows(GRADE, &[noted("other")])?;
    let run = test.start()?;
    assert!(test.is_blocked(run)?);
    test.record_rows(GRADE, &[noted("")])?;
    assert_eq!(test.gather(run)?, ["ion | 1 | a"]);
    Ok(())
}

#[test]
fn an_empty_set_blocks_if_the_rule_says_so() -> TestResult {
    let mut schema = schema(vec![of_submissions(MatchBlocks::IfUnmatched)])?;
    let mut not_blocked = Fixture::with_schema(schema.clone())?;
    schema.block_if_empty(GATHER, GRADES)?;
    let mut test = Fixture::with_schema(schema)?;
    for test in [&mut not_blocked, &mut test] {
        test.record_rows(STUDENT, &[row("ion", "")])?;
    }
    let run = not_blocked.start()?;
    // No submission is unmatched, because there is none.
    assert_eq!(not_blocked.gather(run)?, ["ion |  | "]);

    let run = test.start()?;
    assert!(test.is_blocked(run)?);
    test.record_rows(SUBMISSION, &[row("1", "ion")])?;
    test.record_rows(GRADE, &[row("a", "1")])?;
    assert_eq!(test.gather(run)?, ["ion | 1 | a"]);
    // The job waits again, and its old output stays.
    test.record_rows(SUBMISSION, &[row("2", "ion")])?;
    assert!(test.is_blocked(run)?);
    Ok(())
}

#[test]
fn a_set_is_not_searched_without_the_one_fact_that_it_needs() -> TestResult {
    let mut schema = kinds()?;
    let gather = schema.add_rule("gather", 1)?;
    schema.add_output(gather, PACKAGE, Cardinality::One)?;
    let student = schema.add_lookup(gather, "Student", STUDENT)?;
    let submissions = schema.add_lookup_set(gather, "Submissions", SUBMISSION)?;
    schema.add_condition(gather, submissions, equals_input(OTHER, student, KEY))?;
    let grades = schema.add_lookup_set(gather, "Grades", GRADE)?;
    schema.add_match(gather, grades, of_submissions(MatchBlocks::Never))?;
    let mut test = Fixture::with_schema(schema)?;
    test.record_rows(SUBMISSION, &[row("1", "ion")])?;
    test.record_rows(GRADE, &[row("a", "1")])?;
    let run = test.start()?;
    let chunk = test.require_claim(run, GATHER)?;
    assert_eq!(read_by_each(&chunk)?, [" |  | "]);
    test.engine.cancel_run(run, NOW)?;

    test.record_rows(STUDENT, &[row("ion", ""), row("ana", "")])?;
    let run = test.start()?;
    assert_eq!(test.counts(run, GATHER)?.several_found, 1);
    assert!(test.claim(run, GATHER)?.is_none());
    let searched: Vec<i64> = Connection::open(test.file.path_str()?)?
        .prepare(
            "SELECT input_position FROM facts_searches
             WHERE attempt_id = (SELECT MAX(attempt_id) FROM facts_attempts)",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(searched, [0], "the sets were searched");
    test.end(run)?;
    // It fails the same way, so nothing has changed.
    test.retract(STUDENT, "ana")?;
    let run = test.start()?;
    let chunk = test.require_claim(run, GATHER)?;
    assert_eq!(read_by_each(&chunk)?, ["ion | 1 | a"]);
    Ok(())
}

#[test]
fn a_result_is_rejected_if_a_set_has_changed() -> TestResult {
    let mut test = Fixture::with_match(of_submissions(MatchBlocks::Never))?;
    test.record_rows(STUDENT, &[row("ion", "")])?;
    test.record_rows(SUBMISSION, &[row("1", "ion")])?;
    test.record_rows(GRADE, &[row("a", "1")])?;
    let run = test.start()?;
    let mut chunk = test.require_claim(run, GATHER)?;
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
    chunk.complete(attempt, &test.rows(PACKAGE, &[row("ion", "")])?)?;
    test.record_rows(GRADE, &[row("b", "1")])?;
    assert_eq!(test.finish(&mut chunk)?.rejected, 1);
    assert_eq!(test.gather(run)?, ["ion | 1 | a b"]);
    Ok(())
}

#[test]
fn a_seed_shuffles_each_set_the_same_way_each_time() -> TestResult {
    let mut test = Fixture::with_schema(schema(Vec::new())?)?;
    test.record_rows(STUDENT, &[row("ion", "")])?;
    let names: Vec<String> = (10..30).map(|number| number.to_string()).collect();
    let rows: Vec<Row<'_>> = names.iter().map(|name| row(name, "")).collect();
    test.record_rows(GRADE, &rows)?;
    let mut order_for = |seed| -> Result<Vec<String>, Box<dyn Error>> {
        test.engine.shuffle_sets(seed);
        let run = test.start()?;
        let order = keys(&test.require_claim(run, GATHER)?, 0, GRADES)?;
        test.engine.cancel_run(run, NOW)?;
        Ok(order)
    };
    let first = order_for(1)?;
    assert_ne!(first, order_for(2)?);
    assert_eq!(first, order_for(1)?);
    let mut sorted = first.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, names);
    assert_ne!(first, names);
    Ok(())
}

#[test]
fn sets_are_checked_when_declared() -> TestResult {
    let mut schema = schema(Vec::new())?;
    let submission = schema.add_lookup(GATHER, "Submission", SUBMISSION)?;
    let last = schema.add_lookup_set(GATHER, "Last", GRADE)?;
    let with = |set, conditions, checked| Match {
        set,
        conditions,
        null_checks: vec![NullCheck {
            property: checked,
            is_null: false,
        }],
        blocks: MatchBlocks::Never,
    };
    let equal = |property, set_property| vec![compare(property, Comparison::Equal, set_property)];
    for (input, matched, expected) in [
        (
            last,
            with(submission, equal(OTHER, KEY), AT),
            "has one fact",
        ),
        (
            submission,
            with(GRADES, equal(OTHER, KEY), AT),
            "is not a set",
        ),
        (
            GRADES,
            with(last, equal(OTHER, KEY), AT),
            "inputs declared before it",
        ),
        (last, with(GRADES, vec![], AT), "at least one property"),
        (last, with(GRADES, equal(OTHER, AT), AT), "different types"),
        (
            last,
            with(GRADES, equal(OTHER, KEY), KEY),
            "it always has a value",
        ),
    ] {
        let refused = message(schema.add_match(GATHER, input, matched));
        assert!(refused.contains(expected), "{refused}");
    }
    let refused = [
        message(schema.add_condition(GATHER, last, equals_input(OTHER, GRADES, KEY))),
        message(schema.add_null_check(
            GATHER,
            last,
            GRADES,
            NullCheck {
                property: OTHER,
                is_null: true,
            },
        )),
    ];
    for refused in refused {
        assert!(refused.contains("which is a set: add a match"), "{refused}");
    }
    let check = NullCheck {
        property: OTHER,
        is_null: true,
    };
    let unknown = message(schema.add_null_check(GATHER, InputId(9), GRADES, check));
    assert!(unknown.contains("has no input 9"), "{unknown}");
    assert!(message(schema.block_if_empty(GATHER, submission)).contains("is not a set"));
    assert!(message(schema.block_if_missing(GATHER, last)).contains("does not search for one"));
    Ok(())
}

#[test]
fn a_set_that_blocks_cannot_search_with_an_optional_input() -> TestResult {
    let mut schema = schema(Vec::new())?;
    let submission = schema.add_lookup(GATHER, "Submission", SUBMISSION)?;
    let last = schema.add_lookup_set(GATHER, "Last", GRADE)?;
    schema.add_condition(GATHER, last, equals_input(OTHER, submission, KEY))?;
    schema.validate()?;
    let mut if_empty = schema.clone();
    if_empty.block_if_empty(GATHER, last)?;
    schema.add_match(
        GATHER,
        last,
        Match {
            set: SUBMISSIONS,
            ..of_submissions(MatchBlocks::IfUnmatched)
        },
    )?;
    for mut schema in [if_empty, schema] {
        let refused = message(schema.validate());
        assert!(
            refused.contains(
                "the input 'Last' of rule 'gather' blocks jobs, but finds nothing without \
                 'Submission', which may be missing: require 'Submission', or remove what blocks \
                 the jobs"
            ),
            "{refused}"
        );
        schema.block_if_missing(GATHER, submission)?;
        schema.validate()?;
    }
    Ok(())
}

/// The last set matches the grades, which are empty without an optional submission, and all submissions.
#[test]
fn a_set_that_blocks_cannot_search_with_an_optional_input_through_another_set() -> TestResult {
    let mut schema = kinds()?;
    let gather = schema.add_rule("gather", 1)?;
    schema.add_output(gather, PACKAGE, Cardinality::One)?;
    schema.add_anchor(gather, "Student", STUDENT)?;
    schema.add_lookup_set(gather, "Submissions", SUBMISSION)?;
    let submission = schema.add_lookup(gather, "Submission", SUBMISSION)?;
    let grades = schema.add_lookup_set(gather, "Grades", GRADE)?;
    schema.add_condition(gather, grades, equals_input(OTHER, submission, KEY))?;
    let of_grades = |blocks| Match {
        set: grades,
        conditions: vec![compare(KEY, Comparison::Equal, KEY)],
        ..of_submissions(blocks)
    };
    let with_last = |matches: [Match; 2], if_empty: bool| -> Result<Schema, Box<dyn Error>> {
        let mut schema = schema.clone();
        let middle = schema.add_lookup_set(gather, "Middle", GRADE)?;
        schema.add_match(gather, middle, of_grades(MatchBlocks::Never))?;
        let last = schema.add_lookup_set(gather, "Last", GRADE)?;
        for mut matched in matches {
            if matched.set == grades {
                matched.set = middle;
            }
            schema.add_match(gather, last, matched)?;
        }
        if if_empty {
            schema.block_if_empty(gather, last)?;
        }
        Ok(schema)
    };
    let (never, unmatched) = (MatchBlocks::Never, MatchBlocks::IfUnmatched);

    // An empty set has no unmatched facts.
    with_last([of_grades(unmatched), of_submissions(never)], false)?.validate()?;
    for mut schema in [
        with_last([of_grades(never), of_submissions(never)], true)?,
        with_last([of_grades(never), of_submissions(unmatched)], false)?,
    ] {
        let refused = message(schema.validate());
        assert!(
            refused.contains(
                "'Last' of rule 'gather' blocks jobs, but finds nothing without 'Submission'"
            ),
            "{refused}"
        );
        schema.block_if_missing(gather, submission)?;
        schema.validate()?;
    }
    Ok(())
}

#[test]
fn a_job_is_stale_when_a_fact_belongs_to_another_fact_of_the_set() -> TestResult {
    let mut schema = schema(vec![of_submissions(MatchBlocks::IfUnmatched)])?;
    schema.invalidate_when_any_of_these_change(GATHER, GRADES, &[NOTE])?;
    let mut test = Fixture::with_schema(schema)?;
    test.record_rows(STUDENT, &[row("ion", "")])?;
    test.record_rows(SUBMISSION, &[row("1", "ion"), row("2", "ion")])?;
    test.record_rows(GRADE, &[row("a", "1"), row("b", "2")])?;
    let run = test.start()?;
    assert_eq!(test.gather(run)?, ["ion | 1 2 | a b"]);

    test.record_rows(GRADE, &[row("a", "2"), row("b", "1")])?;
    let mut chunk = test.claim(run, GATHER)?.ok_or("nothing to run")?;
    // Now one submission has no grade.
    test.record_rows(GRADE, &[row("b", "2")])?;
    let attempts = named_attempts(&chunk)?;
    for (name, attempt) in attempts {
        chunk.complete(attempt, &test.rows(PACKAGE, &[row(&name, "")])?)?;
    }
    assert_eq!(test.finish(&mut chunk)?.accepted, 0);
    assert!(test.is_blocked(run)?);
    Ok(())
}

/// If each fact kept its own list of what it finds, this would take gigabytes.
#[test]
fn many_facts_can_share_a_value() -> TestResult {
    const COUNT: usize = 5_000;
    let same = compare(OTHER, Comparison::Equal, OTHER);
    let another = compare(KEY, Comparison::NotEqual, KEY);
    for conditions in [vec![same], vec![same, another], vec![another]] {
        let matched = Match {
            conditions,
            ..of_submissions(MatchBlocks::IfUnmatched)
        };
        let mut test = Fixture::with_schema(unrelated(vec![matched])?)?;
        let names: Vec<String> = (0..COUNT).map(|index| index.to_string()).collect();
        let rows: Vec<Row> = names.iter().map(|name| row(name, "same")).collect();
        test.record_rows(STUDENT, &[row("ion", "")])?;
        test.record_rows(SUBMISSION, &rows)?;
        test.record_rows(GRADE, &rows)?;
        let run = test.start()?;
        let chunk = test.claim(run, GATHER)?.ok_or("nothing to run")?;
        assert_eq!(chunk.input_rows(0, GRADES).len(), COUNT);
    }
    Ok(())
}

/// A match and conditions that use everything that is saved.
fn detailed(blocks: MatchBlocks) -> Result<Schema, Box<dyn Error>> {
    let check = |property, is_null| NullCheck { property, is_null };
    let mut schema = schema(vec![
        of_submissions(blocks),
        Match {
            conditions: vec![
                compare(OTHER, Comparison::NotEqual, KEY),
                compare(NOTE, Comparison::Equal, NOTE),
            ],
            null_checks: vec![check(AT, true), check(OTHER, false)],
            ..of_submissions(blocks)
        },
    ])?;
    let null = Condition {
        property: NOTE,
        comparison: Comparison::NotEqual,
        value: SearchedValue::Constant(None),
    };
    schema.add_condition(GATHER, GRADES, null)?;
    schema.add_null_check(GATHER, GRADES, STUDENT_INPUT, check(AT, true))?;
    Ok(schema)
}

#[test]
fn only_what_a_set_finds_needs_a_migration() -> TestResult {
    let test = Fixture::with_schema(detailed(MatchBlocks::Never)?)?;
    let mut blocked = detailed(MatchBlocks::IfNullOrUnmatched)?;
    blocked.block_if_empty(GATHER, GRADES)?;
    assert!(!open(blocked, &test.file)?.needs_migration());

    let mut another_match = detailed(MatchBlocks::Never)?;
    another_match.add_match(GATHER, GRADES, of_submissions(MatchBlocks::Never))?;
    let mut another_check = detailed(MatchBlocks::Never)?;
    let check = NullCheck {
        property: AT,
        is_null: false,
    };
    another_check.add_null_check(GATHER, GRADES, STUDENT_INPUT, check)?;
    for other in [schema(Vec::new())?, another_match, another_check] {
        let mut engine = open(other, &test.file)?;
        assert!(engine.needs_migration());
        assert!(message(engine.migrate()).contains("'gather' was saved with other inputs"));
    }
    Ok(())
}

#[test]
fn damage_to_saved_sets_is_found() -> TestResult {
    for damage in [
        "UPDATE facts_rule_conditions SET comparison = 9 WHERE match_position = 1",
        "UPDATE facts_rule_conditions SET match_position = 5 WHERE match_position = 1",
        "UPDATE facts_rule_conditions SET source_input_position = 0 WHERE position = 3",
        "UPDATE facts_rule_conditions SET source_property_position = 9 WHERE match_position = 1",
        "UPDATE facts_rule_conditions SET constant = x'00' WHERE match_position = 1",
        "UPDATE facts_rule_conditions
         SET source_input_position = NULL, source_property_position = NULL
         WHERE match_position = 1",
        // The last one then belongs to the first match, but is saved after the second one.
        "UPDATE facts_rule_conditions SET match_position = 0 WHERE input_position = 2 AND position = 3",
        "UPDATE facts_rule_null_checks SET match_position = 0 WHERE position = 2",
        "UPDATE facts_rule_null_checks SET match_position = 7 WHERE match_position = 1",
        "UPDATE facts_rule_null_checks SET source_input_position = 0 WHERE match_position = 1",
        "UPDATE facts_rule_null_checks SET is_null = 2",
        "UPDATE facts_rule_null_checks SET source_property_position = 0",
        "INSERT INTO facts_rule_picks VALUES (0, 1, 0, 3, 1)",
        "UPDATE facts_rule_inputs SET role = 1 WHERE position = 2",
        "UPDATE facts_rule_inputs SET role = 9 WHERE position = 2",
        "DROP INDEX facts_idx_k3_versions_lookup_p1",
        "DROP INDEX facts_idx_k3_versions_lookup_p2",
    ] {
        let test = Fixture::with_schema(detailed(MatchBlocks::Never)?)?;
        Connection::open(test.file.path_str()?)?.execute(damage, [])?;
        let opened = open(detailed(MatchBlocks::Never)?, &test.file);
        assert!(message(opened).contains("damaged"), "{damage}");
    }
    Ok(())
}

#[test]
fn damage_to_what_a_set_found_is_found() -> TestResult {
    for damage in [
        "UPDATE facts_searches SET outcome = 2 WHERE input_position = 2",
        "DELETE FROM facts_searches WHERE input_position = 2",
        // The older version of the only submission.
        "INSERT INTO facts_observations
         SELECT attempt_id, input_position, version_id - 1, projection FROM facts_observations
         WHERE input_position = 1",
    ] {
        let mut test = Fixture::with_match(of_submissions(MatchBlocks::Never))?;
        test.record_rows(STUDENT, &[row("ion", "")])?;
        test.record_rows(SUBMISSION, &[row("1", "")])?;
        test.record_rows(SUBMISSION, &[row("1", "ion")])?;
        let run = test.start()?;
        assert_eq!(test.gather(run)?, ["ion | 1 | "]);
        Connection::open(test.file.path_str()?)?.execute(damage, [])?;
        assert!(
            matches!(
                test.frontier(run, GATHER),
                Err(EngineError::Database(DatabaseError::Damaged { .. }))
            ),
            "{damage}"
        );
    }
    Ok(())
}

#[test]
fn many_sets_that_match_each_other_are_checked_quickly() -> TestResult {
    let mut schema = schema(Vec::new())?;
    for number in 0..60 {
        let set = schema.add_lookup_set(GATHER, &format!("Set {number}"), GRADE)?;
        for earlier in [set.0 - 1, set.0 - 2].map(InputId) {
            let matched = Match {
                set: earlier,
                conditions: vec![compare(KEY, Comparison::Equal, KEY)],
                ..of_submissions(MatchBlocks::IfUnmatched)
            };
            schema.add_match(GATHER, set, matched)?;
        }
    }
    // Checking each path between the sets would take years.
    schema.validate()?;
    Ok(())
}

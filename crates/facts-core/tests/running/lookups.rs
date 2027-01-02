//! Lookups and picks.

use facts_core::{Comparison, Condition, Fingerprint, NullCheck, Pick, PickOrder, SearchedValue};
use facts_test_support::fp;

use super::*;

pub(super) const STUDENT: KindId = KindId(0);
pub(super) const SUBMISSION: KindId = KindId(1);
pub(super) const SUPERVISOR: KindId = KindId(2);
pub(super) const GRADE: KindId = KindId(3);
pub(super) const PACKAGE: KindId = KindId(4);

pub(super) const PACK: RuleId = RuleId(0);
const MARK: RuleId = RuleId(1);

pub(super) const STUDENT_INPUT: InputId = InputId(0);
pub(super) const SUBMISSION_INPUT: InputId = InputId(1);
const SUPERVISOR_INPUT: InputId = InputId(2);

pub(super) const KEY: PropertyId = PropertyId(0);
/// The student's supervisor, and the student of a submission or grade.
pub(super) const OTHER: PropertyId = PropertyId(1);
pub(super) const NOTE: PropertyId = PropertyId(2);
pub(super) const AT: PropertyId = PropertyId(3);

pub(super) fn equals_input(property: PropertyId, input: InputId, source: PropertyId) -> Condition {
    Condition {
        property,
        comparison: Comparison::Equal,
        value: SearchedValue::Input(input, source),
    }
}

/// Each kind has a key, another name, a note and a number, which are all optional except the key.
pub(super) fn kinds() -> Result<Schema, Box<dyn Error>> {
    let mut schema = Schema::default();
    for name in ["student", "submission", "supervisor", "grade", "package"] {
        let kind = schema.add_kind(name)?;
        for (name, property_type, role) in [
            ("key", PropertyType::Text, PropertyRole::Key),
            ("other", PropertyType::Text, PropertyRole::Optional),
            ("note", PropertyType::Text, PropertyRole::Optional),
            ("at", PropertyType::Integer, PropertyRole::Optional),
        ] {
            schema.add_property(kind, prop(name, property_type, Keep::Value, role))?;
        }
    }
    schema.add_partition_property(prop(
        "year",
        PropertyType::Integer,
        Keep::Value,
        PropertyRole::Key,
    ))?;
    Ok(schema)
}

/// `pack` reads a student, one of their submissions, and their supervisor if they have one. `mark`
/// makes a grade of each submission.
fn schema(picks: &[(PickOrder, PropertyId)]) -> Result<Schema, Box<dyn Error>> {
    let mut schema = kinds()?;
    let pack = schema.add_rule("pack", ImplementationVersion(1))?;
    schema.add_output(pack, PACKAGE, Cardinality::One)?;
    schema.add_anchor(pack, "Student", STUDENT)?;
    let submission = schema.add_lookup(pack, "Submission", SUBMISSION)?;
    schema.add_condition(pack, submission, equals_input(OTHER, STUDENT_INPUT, KEY))?;
    for &(order, property) in picks {
        schema.add_pick(pack, submission, Pick { order, property })?;
    }
    schema.block_if_missing(pack, submission)?;
    let supervisor = schema.add_lookup(pack, "Supervisor", SUPERVISOR)?;
    schema.add_condition(pack, supervisor, equals_input(KEY, STUDENT_INPUT, OTHER))?;
    let mark = schema.add_rule("mark", ImplementationVersion(1))?;
    schema.add_output(mark, GRADE, Cardinality::One)?;
    schema.add_anchor(mark, "Submission", SUBMISSION)?;
    Ok(schema)
}

pub(super) struct Row<'a> {
    pub(super) key: &'a str,
    pub(super) other: Option<&'a str>,
    pub(super) note: &'a str,
    pub(super) at: Option<i64>,
}

pub(super) fn row<'a>(key: &'a str, other: &'a str) -> Row<'a> {
    Row {
        key,
        other: Some(other),
        note: "",
        at: None,
    }
}

impl Fixture {
    pub(super) fn with_lookups(picks: &[(PickOrder, PropertyId)]) -> Result<Self, Box<dyn Error>> {
        Self::with_schema(schema(picks)?)
    }

    pub(super) fn rows(&self, kind: KindId, rows: &[Row<'_>]) -> Result<FactBatch, Box<dyn Error>> {
        let mut batch = FactBatch::new(self.engine.schema());
        for row in rows {
            batch.add(RowKind::Kind(kind))?;
            batch.set(KEY, Value::Text(row.key))?;
            batch.set(OTHER, row.other.map_or(Value::Missing, Value::Text))?;
            batch.set(NOTE, Value::Text(row.note))?;
            batch.set(AT, row.at.map_or(Value::Missing, Value::Integer))?;
        }
        Ok(batch)
    }

    pub(super) fn record_rows(&mut self, kind: KindId, rows: &[Row<'_>]) -> TestResult {
        let mut changes = ChangeSet::new(self.engine.schema());
        changes.record(&self.rows(kind, rows)?, "")?;
        self.engine.save(self.partition, &changes, NOW, &NEVER)?;
        Ok(())
    }

    pub(super) fn counts(&mut self, run: RunId, rule: RuleId) -> Result<JobCounts, EngineError> {
        Ok(self.frontier(run, rule)?.counts())
    }

    /// Runs `pack` for all students that must run. Returns the keys of what each read.
    fn pack(&mut self, run: RunId) -> Result<Vec<Vec<String>>, Box<dyn Error>> {
        let mut read = Vec::new();
        let Some(mut chunk) = self.claim(run, PACK)? else {
            return Ok(read);
        };
        for (index, job) in chunk.jobs().to_vec().into_iter().enumerate() {
            let keys = keys_read(&chunk, index)?;
            let name = keys.first().ok_or("no anchor")?.clone();
            chunk.complete(job.attempt, &self.rows(PACKAGE, &[row(&name, "")])?)?;
            read.push(keys);
        }
        assert_eq!(
            self.finish(&mut chunk)?,
            accepted(u32::try_from(read.len())?)
        );
        Ok(read)
    }

    fn errors(&self) -> Result<Vec<(i64, String)>, Box<dyn Error>> {
        let conn = Connection::open(self.file.path_str()?)?;
        let mut statement = conn.prepare(
            "SELECT error_kind, error_message FROM facts_attempts
             WHERE error_kind IS NOT NULL ORDER BY attempt_id",
        )?;
        Ok(statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?)
    }
}

/// The keys of the facts that a job read, or `-` for an input without one.
fn keys_read(chunk: &Chunk, job: usize) -> Result<Vec<String>, Box<dyn Error>> {
    [STUDENT_INPUT, SUBMISSION_INPUT, SUPERVISOR_INPUT]
        .into_iter()
        .map(|input| match *chunk.input_rows(job, input) {
            [] => Ok("-".to_owned()),
            [row] => text(chunk.input_facts(input).ok_or("no input")?, row, KEY),
            _ => Err("a lookup gave several facts".into()),
        })
        .collect()
}

#[test]
fn a_job_reads_the_facts_that_its_lookups_find() -> TestResult {
    let mut test = Fixture::with_lookups(&[])?;
    test.record_rows(
        STUDENT,
        &[row("ion", "popa"), row("ana", "nobody"), row("dan", "popa")],
    )?;
    test.record_rows(
        SUBMISSION,
        &[row("1", "ion"), row("2", "ana"), row("3", "?")],
    )?;
    test.record_rows(SUPERVISOR, &[row("popa", "")])?;
    let run = test.start()?;
    let counts = test.counts(run, PACK)?;
    assert_eq!((counts.to_run, counts.blocked), (2, 1));
    assert_eq!(test.pack(run)?, [["ion", "1", "popa"], ["ana", "2", "-"]]);

    test.record_rows(SUBMISSION, &[row("4", "dan")])?;
    assert_eq!(test.pack(run)?, [["dan", "4", "popa"]]);
    assert_eq!(test.counts(run, PACK)?.up_to_date, 3);
    Ok(())
}

#[test]
fn jobs_that_find_the_same_fact_share_it() -> TestResult {
    let mut test = Fixture::with_lookups(&[])?;
    test.record_rows(STUDENT, &[row("ion", "popa"), row("dan", "popa")])?;
    test.record_rows(SUBMISSION, &[row("1", "ion"), row("2", "dan")])?;
    test.record_rows(SUPERVISOR, &[row("popa", "")])?;
    let run = test.start()?;
    let chunk = test.require_claim(run, PACK)?;
    let supervisors = chunk.input_facts(SUPERVISOR_INPUT).ok_or("no input")?;
    assert_eq!(supervisors.len(), 1);
    assert_eq!(chunk.input_rows(0, SUPERVISOR_INPUT), [0]);
    assert_eq!(chunk.input_rows(1, SUPERVISOR_INPUT), [0]);
    assert_eq!(chunk.input_rows(2, SUPERVISOR_INPUT), []);
    assert_eq!(chunk.input_rows(0, InputId(9)), []);
    Ok(())
}

#[test]
fn a_job_is_stale_when_its_search_gives_another_answer() -> TestResult {
    let mut test = Fixture::with_lookups(&[(PickOrder::Max, AT)])?;
    let submission = |key, at| Row {
        at: Some(at),
        ..row(key, "ion")
    };
    test.record_rows(STUDENT, &[row("ion", "popa")])?;
    test.record_rows(SUBMISSION, &[submission("7", 7)])?;
    let run = test.start()?;
    assert_eq!(test.pack(run)?, [["ion", "7", "-"]]);

    // An older one changes nothing, and neither does one of somebody else.
    test.record_rows(SUBMISSION, &[submission("6", 6), row("9", "dan")])?;
    assert_eq!(test.counts(run, PACK)?.up_to_date, 1);
    test.record_rows(SUBMISSION, &[submission("8", 8)])?;
    assert_eq!(test.pack(run)?, [["ion", "8", "-"]]);
    // It reads the older one again.
    test.retract(SUBMISSION, "8")?;
    assert_eq!(test.pack(run)?, [["ion", "7", "-"]]);

    test.record_rows(SUPERVISOR, &[row("popa", "")])?;
    assert_eq!(test.pack(run)?, [["ion", "7", "popa"]]);
    test.retract(SUPERVISOR, "popa")?;
    assert_eq!(test.pack(run)?, [["ion", "7", "-"]]);

    // Without a submission, the job waits, and its old output stays.
    test.retract(SUBMISSION, "7")?;
    test.retract(SUBMISSION, "6")?;
    assert_eq!(test.counts(run, PACK)?.blocked, 1);
    assert_eq!(test.pack(run)?.len(), 0);
    assert_eq!(test.engine_keys(PACKAGE)?, ["ion"]);
    Ok(())
}

impl Fixture {
    fn engine_keys(&mut self, kind: KindId) -> Result<Vec<String>, Box<dyn Error>> {
        let page = self
            .engine
            .current_page(self.partition, kind, None, None, 100, &NEVER)?;
        (0..page.facts.len())
            .map(|row| text(&page.facts, row, KEY))
            .collect()
    }
}

#[test]
fn what_a_lookup_searches_with_counts_even_if_it_is_not_declared() -> TestResult {
    let mut schema = schema(&[])?;
    schema.invalidate_only_by_existence(PACK, STUDENT_INPUT)?;
    schema.invalidate_when_any_of_these_change(PACK, SUBMISSION_INPUT, &[NOTE])?;
    let mut test = Fixture::with_schema(schema)?;
    test.record_rows(STUDENT, &[row("ion", "popa")])?;
    test.record_rows(SUBMISSION, &[row("1", "ion")])?;
    let run = test.start()?;
    assert_eq!(test.pack(run)?.len(), 1);

    let noted = Row {
        note: "new",
        ..row("ion", "popa")
    };
    test.record_rows(STUDENT, &[noted])?;
    let dated = Row {
        at: Some(5),
        ..row("1", "ion")
    };
    test.record_rows(SUBMISSION, &[dated])?;
    assert_eq!(test.counts(run, PACK)?.up_to_date, 1);

    // Both supervisors are unknown, so the lookup still finds nothing.
    test.record_rows(STUDENT, &[row("ion", "rusu")])?;
    assert_eq!(test.pack(run)?.len(), 1);
    Ok(())
}

#[test]
fn another_fact_makes_a_job_stale_even_if_it_says_the_same() -> TestResult {
    let mut schema = schema(&[(PickOrder::Max, AT)])?;
    schema.invalidate_only_by_existence(PACK, SUBMISSION_INPUT)?;
    let mut test = Fixture::with_schema(schema)?;
    test.record_rows(STUDENT, &[row("ion", "")])?;
    test.record_rows(SUBMISSION, &[row("1", "ion")])?;
    let run = test.start()?;
    assert_eq!(test.pack(run)?, [["ion", "1", "-"]]);
    let newer = Row {
        at: Some(1),
        ..row("2", "ion")
    };
    test.record_rows(SUBMISSION, &[newer])?;
    assert_eq!(test.pack(run)?, [["ion", "2", "-"]]);
    Ok(())
}

#[test]
fn a_job_that_finds_several_facts_fails_and_is_not_claimed() -> TestResult {
    let mut test = Fixture::with_lookups(&[])?;
    test.record_rows(STUDENT, &[row("ion", ""), row("ana", "")])?;
    test.record_rows(
        SUBMISSION,
        &[row("1", "ion"), row("2", "ion"), row("3", "ana")],
    )?;
    let run = test.start()?;
    let counts = test.counts(run, PACK)?;
    assert_eq!((counts.to_run, counts.several_found), (1, 1));
    // The only job that could be in the first chunk fails, so the next one is claimed.
    let mut frontier = test.frontier(run, PACK)?;
    let mut chunk = test
        .engine
        .claim(&mut frontier, 1, NOW, &NEVER)?
        .ok_or("no jobs")?;
    assert_eq!(keys_read(&chunk, 0)?, ["ana", "3", "-"]);
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
    chunk.complete(attempt, &test.rows(PACKAGE, &[row("ana", "")])?)?;
    test.finish(&mut chunk)?;
    let message = "The lookup 'Submission' found 2 facts of kind 'submission': 1; 2";
    assert_eq!(test.errors()?, [(3, message.to_owned())]);

    // It would fail the same way, so this run does not try it again. The next one does.
    test.record_rows(SUBMISSION, &[row("4", "ion")])?;
    let counts = test.counts(run, PACK)?;
    assert_eq!((counts.several_found, counts.failed_before), (0, 1));
    test.end(run)?;
    let run = test.start()?;
    assert_eq!(test.counts(run, PACK)?.several_found, 1);
    assert_eq!(test.pack(run)?.len(), 0);
    assert_eq!(test.errors()?.len(), 2);

    test.retract(SUBMISSION, "1")?;
    test.retract(SUBMISSION, "2")?;
    assert_eq!(test.pack(run)?, [["ion", "4", "-"]]);
    Ok(())
}

#[test]
fn the_error_names_a_few_of_many_facts() -> TestResult {
    let mut test = Fixture::with_lookups(&[])?;
    test.record_rows(STUDENT, &[row("ion", "")])?;
    let names: Vec<String> = (10..30).map(|number| number.to_string()).collect();
    let rows: Vec<Row<'_>> = names.iter().map(|name| row(name, "ion")).collect();
    test.record_rows(SUBMISSION, &rows)?;
    let run = test.start()?;
    assert!(test.claim(run, PACK)?.is_none());
    let errors = test.errors()?;
    let (_, message) = errors.first().ok_or("no error")?;
    assert!(message.ends_with("18; 19; and 10 more"), "{message}");
    Ok(())
}

#[test]
fn picks_break_ties_in_order() -> TestResult {
    let mut test = Fixture::with_lookups(&[(PickOrder::Max, AT)])?;
    let at = |key, at| Row {
        at,
        ..row(key, "ion")
    };
    test.record_rows(STUDENT, &[row("ion", "")])?;
    test.record_rows(SUBMISSION, &[at("1", None), at("2", Some(-5))])?;
    let run = test.start()?;
    assert_eq!(test.pack(run)?, [["ion", "2", "-"]]);
    test.record_rows(SUBMISSION, &[at("3", Some(-5))])?;
    assert_eq!(test.counts(run, PACK)?.several_found, 1);
    test.record_rows(SUBMISSION, &[at("3", Some(-6))])?;
    assert_eq!(test.counts(run, PACK)?.up_to_date, 1);
    Ok(())
}

#[test]
fn a_job_waits_for_the_job_that_makes_what_it_finds() -> TestResult {
    let mut schema = kinds()?;
    // Declared before the rule whose output it reads.
    let report = schema.add_rule("report", ImplementationVersion(1))?;
    schema.add_output(report, PACKAGE, Cardinality::One)?;
    schema.add_anchor(report, "Student", STUDENT)?;
    let grade = schema.add_lookup(report, "Grade", GRADE)?;
    schema.add_condition(report, grade, equals_input(OTHER, STUDENT_INPUT, KEY))?;
    let mark = schema.add_rule("mark", ImplementationVersion(1))?;
    schema.add_output(mark, GRADE, Cardinality::Many)?;
    schema.add_anchor(mark, "Submission", SUBMISSION)?;
    let mut test = Fixture::with_schema(schema)?;

    test.record_rows(STUDENT, &[row("ion", "")])?;
    test.record_rows(SUBMISSION, &[row("1", "ion"), row("2", "?")])?;
    let run = test.start()?;
    let mark_all = |test: &mut Fixture, note, student| -> TestResult {
        let mut chunk = test.require_claim(run, MARK)?;
        for (name, attempt) in named_attempts(&chunk)? {
            let owner = if name == "1" { "ion" } else { student };
            let grade = Row {
                note,
                ..row(&name, owner)
            };
            chunk.complete(attempt, &test.rows(GRADE, &[grade])?)?;
        }
        test.finish(&mut chunk)?;
        Ok(())
    };
    let report_all = |test: &mut Fixture| -> TestResult {
        let mut chunk = test.require_claim(run, report)?;
        let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
        chunk.complete(attempt, &test.rows(PACKAGE, &[row("ion", "")])?)?;
        assert_eq!(test.finish(&mut chunk)?, accepted(1));
        Ok(())
    };
    // Nothing is there to wait for: the job would run without a grade.
    assert_eq!(test.counts(run, report)?.to_run, 1);
    mark_all(&mut test, "a", "?")?;
    report_all(&mut test)?;

    let changed = Row {
        note: "changed",
        ..row("1", "ion")
    };
    test.record_rows(SUBMISSION, &[changed])?;
    assert_eq!(test.counts(run, report)?.up_to_date, 1);
    test.record_rows(STUDENT, &[row("ion", "changed")])?;
    assert_eq!(test.counts(run, report)?.blocked, 1);
    // The same grade again.
    mark_all(&mut test, "a", "?")?;
    report_all(&mut test)?;

    // Two grades make it fail, but it waits while one of them may still change.
    test.record_rows(SUBMISSION, &[row("2", "x")])?;
    mark_all(&mut test, "b", "ion")?;
    assert_eq!(test.counts(run, report)?.several_found, 1);
    test.record_rows(SUBMISSION, &[row("2", "y")])?;
    assert_eq!(test.counts(run, report)?.blocked, 1);
    test.retract(SUBMISSION, "2")?;
    assert_eq!(test.counts(run, report)?.up_to_date, 1);
    Ok(())
}

#[test]
fn a_result_is_rejected_if_a_lookup_would_find_something_else() -> TestResult {
    let mut test = Fixture::with_lookups(&[(PickOrder::Max, AT)])?;
    test.record_rows(STUDENT, &[row("ion", "popa")])?;
    test.record_rows(SUBMISSION, &[row("1", "ion")])?;
    let run = test.start()?;
    let mut chunk = test.require_claim(run, PACK)?;
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
    chunk.complete(attempt, &test.rows(PACKAGE, &[row("ion", "")])?)?;
    test.record_rows(SUPERVISOR, &[row("popa", "")])?;
    assert_eq!(test.finish(&mut chunk)?.rejected, 1);
    assert_eq!(test.pack(run)?, [["ion", "1", "popa"]]);
    Ok(())
}

#[test]
fn a_rule_without_an_anchor_can_look_facts_up() -> TestResult {
    let mut schema = kinds()?;
    let rule = schema.add_rule("latest", ImplementationVersion(1))?;
    schema.add_output(rule, PACKAGE, Cardinality::One)?;
    let latest = schema.add_lookup(rule, "Latest", SUBMISSION)?;
    let mut chosen = schema.clone();
    let of_ion = SearchedValue::Constant(Some(fp(Value::Text("ion"))?));
    chosen.add_condition(
        rule,
        latest,
        Condition {
            property: OTHER,
            comparison: Comparison::Equal,
            value: of_ion,
        },
    )?;
    for (schema, expected) in [(schema, 0), (chosen, 1)] {
        let mut test = Fixture::with_schema(schema)?;
        test.record_rows(SUBMISSION, &[row("1", "ion"), row("2", "ana")])?;
        let run = test.start()?;
        let counts = test.counts(run, rule)?;
        // Without a condition, both match.
        assert_eq!(
            (counts.to_run, counts.several_found),
            (expected, 1 - expected)
        );
        test.retract(SUBMISSION, "2")?;
        assert_eq!(test.counts(run, rule)?.to_run, 1);
    }
    Ok(())
}

#[test]
fn a_lookup_can_search_with_what_another_one_found() -> TestResult {
    let mut schema = kinds()?;
    let rule = schema.add_rule("chain", ImplementationVersion(1))?;
    schema.add_output(rule, PACKAGE, Cardinality::One)?;
    schema.add_anchor(rule, "Student", STUDENT)?;
    let supervisor = schema.add_lookup(rule, "Supervisor", SUPERVISOR)?;
    schema.add_condition(rule, supervisor, equals_input(OTHER, STUDENT_INPUT, OTHER))?;
    let grade = schema.add_lookup(rule, "Grade", GRADE)?;
    schema.add_condition(rule, grade, equals_input(KEY, supervisor, KEY))?;
    let mut required = schema.clone();
    required.block_if_missing(rule, grade)?;
    let refused = message(required.validate());
    assert!(
        refused.contains("'Supervisor', which may be missing"),
        "{refused}"
    );
    required.block_if_missing(rule, supervisor)?;
    required.validate()?;

    // A supervisor is found by the name of an office here, which several can share.
    let mut test = Fixture::with_schema(schema)?;
    test.record_rows(STUDENT, &[row("ion", "office")])?;
    let run = test.start()?;
    let mut chunk = test.require_claim(run, rule)?;
    assert_eq!(chunk.input_rows(0, supervisor), []);
    assert_eq!(chunk.input_rows(0, grade), []);
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
    chunk.fail(attempt, "no", "")?;
    test.finish(&mut chunk)?;

    test.record_rows(SUPERVISOR, &[row("a", "office"), row("b", "office")])?;
    assert!(test.claim(run, rule)?.is_none());
    assert_eq!(test.counts(run, rule)?.failed_before, 1);
    let conn = Connection::open(test.file.path_str()?)?;
    let searches: i64 = conn.query_row(
        "SELECT COUNT(*) FROM facts_searches WHERE attempt_id = (SELECT MAX(attempt_id) FROM facts_attempts)",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(searches, 1, "the second lookup was searched");
    Ok(())
}

#[test]
fn a_condition_can_exclude_and_null_equals_only_null() -> TestResult {
    let print_of = |text| Ok::<_, Box<dyn Error>>(Some(fp(Value::Text(text))?));
    let by = |comparison, value| Condition {
        property: OTHER,
        comparison,
        value,
    };
    let of_student = SearchedValue::Input(STUDENT_INPUT, OTHER);
    for (condition, expected) in [
        (
            by(Comparison::Equal, SearchedValue::Constant(None)),
            ["none", "none"],
        ),
        (
            by(Comparison::NotEqual, SearchedValue::Constant(None)),
            ["some", "some"],
        ),
        (
            by(
                Comparison::NotEqual,
                SearchedValue::Constant(print_of("x")?),
            ),
            ["none", "none"],
        ),
        (
            by(
                Comparison::NotEqual,
                SearchedValue::Constant(print_of("y")?),
            ),
            ["-", "-"],
        ),
        (by(Comparison::Equal, of_student), ["some", "none"]),
        (by(Comparison::NotEqual, of_student), ["none", "some"]),
    ] {
        let mut schema = kinds()?;
        let rule = schema.add_rule("read", ImplementationVersion(1))?;
        schema.add_output(rule, PACKAGE, Cardinality::One)?;
        schema.add_anchor(rule, "Student", STUDENT)?;
        let submission = schema.add_lookup(rule, "Submission", SUBMISSION)?;
        schema.add_condition(rule, submission, condition)?;
        let mut test = Fixture::with_schema(schema)?;
        let without = |key| Row {
            other: None,
            ..row(key, "")
        };
        test.record_rows(STUDENT, &[row("ion", "x"), without("ana")])?;
        test.record_rows(SUBMISSION, &[row("some", "x"), without("none")])?;
        let run = test.start()?;
        let found = match test.claim(run, rule)? {
            Some(chunk) => (0..chunk.jobs().len())
                .map(|job| Ok(keys_read(&chunk, job)?.swap_remove(1)))
                .collect::<Result<Vec<_>, Box<dyn Error>>>()?,
            // Both facts match, so every job fails.
            None => vec!["-".to_owned(); 2],
        };
        assert_eq!(found, expected, "{condition:?}");
    }
    Ok(())
}

#[test]
fn a_null_check_on_an_earlier_fact_decides_whether_to_search() -> TestResult {
    for (is_null, expected) in [(true, ["-", "1"]), (false, ["1", "-"])] {
        let mut schema = kinds()?;
        let rule = schema.add_rule("read", ImplementationVersion(1))?;
        schema.add_output(rule, PACKAGE, Cardinality::One)?;
        schema.add_anchor(rule, "Student", STUDENT)?;
        schema.invalidate_only_by_existence(rule, STUDENT_INPUT)?;
        let submission = schema.add_lookup(rule, "Submission", SUBMISSION)?;
        let check = NullCheck {
            property: OTHER,
            is_null,
        };
        schema.add_null_check(rule, submission, STUDENT_INPUT, check)?;
        let mut test = Fixture::with_schema(schema)?;
        let without = |key| Row {
            other: None,
            ..row(key, "")
        };
        test.record_rows(STUDENT, &[row("ion", "x"), without("ana")])?;
        test.record_rows(SUBMISSION, &[row("1", "")])?;
        let run = test.start()?;
        let mut chunk = test.require_claim(run, rule)?;
        for (job, expected) in expected.iter().enumerate() {
            assert_eq!(keys_read(&chunk, job)?.get(1).ok_or("no input")?, expected);
        }
        for (name, attempt) in named_attempts(&chunk)? {
            chunk.complete(attempt, &test.rows(PACKAGE, &[row(&name, "")])?)?;
        }
        test.finish(&mut chunk)?;
        // The job depends on the checked property, though it does not declare it.
        test.record_rows(STUDENT, &[row("ana", "x")])?;
        assert_eq!(test.counts(run, rule)?.to_run, 1);
    }
    Ok(())
}

#[test]
fn what_was_searched_for_is_saved() -> TestResult {
    let mut test = Fixture::with_lookups(&[])?;
    test.record_rows(
        STUDENT,
        &[Row {
            other: None,
            ..row("ion", "")
        }],
    )?;
    test.record_rows(SUBMISSION, &[row("1", "ion")])?;
    let run = test.start()?;
    assert_eq!(test.pack(run)?, [["ion", "1", "-"]]);
    let conn = Connection::open(test.file.path_str()?)?;
    let saved: Vec<(i64, i64, Option<Vec<u8>>)> = conn
        .prepare(
            "SELECT s.input_position, s.outcome, v.value FROM facts_searches s
             JOIN facts_search_values v USING (attempt_id, input_position) ORDER BY 1",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    assert_eq!(saved, [(1, 1, Some(b"ion".to_vec())), (2, 0, None)]);
    Ok(())
}

#[test]
fn lookups_are_checked_when_declared() -> TestResult {
    let mut schema = schema(&[(PickOrder::Max, AT)])?;
    let private = schema.add_property(
        STUDENT,
        prop(
            "private",
            PropertyType::Text,
            Keep::Hash,
            PropertyRole::Optional,
        ),
    )?;
    let constant = |property, value: Option<Fingerprint>| Condition {
        property,
        comparison: Comparison::Equal,
        value: SearchedValue::Constant(value),
    };
    let text = Some(fp(Value::Text("x"))?);
    for (input, condition, expected) in [
        (
            STUDENT_INPUT,
            constant(KEY, text),
            "is an anchor and not a lookup",
        ),
        (InputId(9), constant(KEY, text), "has no input 9"),
        (
            SUBMISSION_INPUT,
            constant(PropertyId(9), text),
            "has no property 9",
        ),
        (
            SUBMISSION_INPUT,
            constant(AT, text),
            "can never equal property 'at'",
        ),
        (
            SUBMISSION_INPUT,
            constant(KEY, None),
            "cannot be compared with null: it always has a value",
        ),
        (
            SUBMISSION_INPUT,
            equals_input(KEY, SUBMISSION_INPUT, KEY),
            "inputs declared before it",
        ),
        (
            SUBMISSION_INPUT,
            equals_input(KEY, SUPERVISOR_INPUT, KEY),
            "inputs declared before it",
        ),
        (
            SUBMISSION_INPUT,
            equals_input(KEY, STUDENT_INPUT, AT),
            "different types",
        ),
        (
            SUBMISSION_INPUT,
            equals_input(KEY, STUDENT_INPUT, private),
            "must both be private",
        ),
        (
            SUBMISSION_INPUT,
            equals_input(KEY, STUDENT_INPUT, PropertyId(9)),
            "has no property 9",
        ),
    ] {
        let refused = message(schema.add_condition(PACK, input, condition));
        assert!(refused.contains(expected), "{refused}");
    }
    let pick = |property| Pick {
        order: PickOrder::Min,
        property,
    };
    let twice = message(schema.add_pick(PACK, SUBMISSION_INPUT, pick(AT)));
    assert!(twice.contains("picks by a property twice"), "{twice}");
    let by_text = message(schema.add_pick(PACK, SUBMISSION_INPUT, pick(NOTE)));
    assert!(by_text.contains("no integer or timestamp"), "{by_text}");
    assert!(
        message(schema.block_if_missing(PACK, STUDENT_INPUT))
            .contains("does not search for one fact")
    );
    Ok(())
}

#[test]
fn only_what_a_lookup_finds_needs_a_migration() -> TestResult {
    let test = Fixture::with_lookups(&[(PickOrder::Max, AT)])?;
    let mut blocked = schema(&[(PickOrder::Max, AT)])?;
    blocked.block_if_missing(PACK, SUPERVISOR_INPUT)?;
    assert!(open(blocked, &test.file)?.need().is_none());
    let mut more = schema(&[(PickOrder::Max, AT)])?;
    more.add_condition(
        PACK,
        SUBMISSION_INPUT,
        equals_input(NOTE, STUDENT_INPUT, NOTE),
    )?;
    for other in [schema(&[])?, schema(&[(PickOrder::Min, AT)])?, more] {
        let mut engine = open(other, &test.file)?;
        assert_eq!(engine.need(), Some(facts_core::Need::Migration));
        assert!(message(engine.migrate()).contains("'pack' was saved with other inputs"));
    }
    Ok(())
}

#[test]
fn damage_to_lookups_is_found() -> TestResult {
    for damage in [
        "UPDATE facts_searches SET outcome = 9",
        "UPDATE facts_searches SET outcome = 0",
        "DELETE FROM facts_searches WHERE input_position = 1",
        "DELETE FROM facts_observations WHERE input_position = 1",
        "INSERT INTO facts_observations
         SELECT attempt_id, input_position, 999999, projection FROM facts_observations
         WHERE input_position = 1",
    ] {
        let mut test = Fixture::with_lookups(&[])?;
        test.record_rows(STUDENT, &[row("ion", "")])?;
        test.record_rows(SUBMISSION, &[row("1", "ion")])?;
        let run = test.start()?;
        test.pack(run)?;
        Connection::open(test.file.path_str()?)?.execute(damage, [])?;
        assert!(
            matches!(
                test.frontier(run, PACK),
                Err(EngineError::Database(DatabaseError::Damaged { .. }))
            ),
            "{damage}"
        );
    }
    for damage in [
        "INSERT INTO facts_rule_picks VALUES (0, 0, 0, 3, 1)",
        "INSERT INTO facts_rule_picks VALUES (0, 1, 1, 0, 1)",
        "INSERT INTO facts_rule_picks VALUES (0, 1, 0, 3, 7)",
        "INSERT INTO facts_rule_conditions VALUES (1, 0, 0, NULL, 0, 0, x'00', NULL, NULL)",
        "UPDATE facts_rule_conditions SET comparison = 9",
        "UPDATE facts_rule_conditions SET match_position = 0",
        "INSERT INTO facts_rule_null_checks VALUES (1, 0, 0, NULL, 0, 1, 0)",
        "INSERT INTO facts_rule_null_checks VALUES (0, 1, 0, NULL, 0, 1, 2)",
        "INSERT INTO facts_rule_null_checks VALUES (0, 1, 0, NULL, 0, 0, 0)",
        "INSERT INTO facts_rule_null_checks VALUES (0, 1, 0, 0, 0, 1, 0)",
        "UPDATE facts_rule_conditions SET constant = x'00'",
        "UPDATE facts_rule_conditions SET source_input_position = 5",
        "UPDATE facts_rule_conditions SET position = 4",
        "UPDATE facts_rule_inputs SET role = 0 WHERE position = 1",
        "DROP INDEX facts_idx_k1_versions_lookup_p1",
    ] {
        let test = Fixture::with_lookups(&[])?;
        Connection::open(test.file.path_str()?)?.execute(damage, [])?;
        let opened = open(schema(&[])?, &test.file);
        assert!(message(opened).contains("damaged"), "{damage}");
    }
    Ok(())
}

#[test]
fn a_rule_without_an_anchor_reads_what_its_lookup_found() -> TestResult {
    let mut schema = kinds()?;
    let rule = schema.add_rule("latest", ImplementationVersion(1))?;
    schema.add_output(rule, PACKAGE, Cardinality::One)?;
    schema.add_lookup(rule, "Latest", SUBMISSION)?;
    let mut test = Fixture::with_schema(schema)?;
    test.record_rows(SUBMISSION, &[row("1", "")])?;
    let run = test.start()?;
    let mut chunk = test.claim(run, rule)?.ok_or("no jobs")?;
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
    chunk.complete(attempt, &test.rows(PACKAGE, &[row("1", "")])?)?;
    assert_eq!(test.finish(&mut chunk)?, accepted(1));
    assert_eq!(test.counts(run, rule)?.up_to_date, 1);
    test.record_rows(SUBMISSION, &[row("1", "new")])?;
    assert_eq!(test.counts(run, rule)?.to_run, 1);

    let conn = Connection::open(test.file.path_str()?)?;
    conn.execute("DELETE FROM facts_searches", [])?;
    assert!(message(test.frontier(run, rule)).contains("unexpected observation"));
    Ok(())
}

#[test]
fn a_finished_job_waits_if_its_rule_now_requires_what_it_lacked() -> TestResult {
    let mut test = Fixture::with_lookups(&[])?;
    test.record_rows(STUDENT, &[row("ion", "popa")])?;
    test.record_rows(SUBMISSION, &[row("7", "ion")])?;
    let run = test.start()?;
    assert_eq!(test.pack(run)?, [["ion", "7", "-"]]);

    let mut stricter = schema(&[])?;
    stricter.block_if_missing(PACK, SUPERVISOR_INPUT)?;
    test.engine = open(stricter, &test.file)?;
    let run = test.start()?;
    let counts = test.counts(run, PACK)?;
    assert_eq!((counts.blocked, counts.up_to_date), (1, 0));
    test.record_rows(SUPERVISOR, &[row("popa", "")])?;
    assert_eq!(test.pack(run)?, [["ion", "7", "popa"]]);
    Ok(())
}

#[test]
fn a_damaged_fact_is_not_taken_for_a_missing_one() -> TestResult {
    for damage in [
        "UPDATE facts_k2_versions SET is_current = 0",
        "UPDATE facts_k2_versions SET retracted = 2",
        "UPDATE facts_k2_versions SET p0_fp = x'00'",
        "UPDATE facts_k2_versions SET partition_id = 999999",
        "DELETE FROM facts_k2_versions",
    ] {
        let mut test = Fixture::with_lookups(&[])?;
        test.record_rows(STUDENT, &[row("ion", "popa")])?;
        test.record_rows(SUBMISSION, &[row("7", "ion")])?;
        test.record_rows(SUPERVISOR, &[row("popa", "")])?;
        // A retracted one is fine.
        test.record_rows(SUPERVISOR, &[row("gone", "")])?;
        test.retract(SUPERVISOR, "gone")?;
        let run = test.start()?;
        assert_eq!(test.pack(run)?, [["ion", "7", "popa"]]);
        let conn = Connection::open(test.file.path_str()?)?;
        conn.pragma_update(None, "foreign_keys", false)?;
        conn.execute(damage, [])?;
        assert!(
            matches!(
                test.frontier(run, PACK),
                Err(EngineError::Database(DatabaseError::Damaged { .. }))
            ),
            "{damage}"
        );
    }
    Ok(())
}

#[test]
fn a_lookup_finds_only_facts_of_its_partition() -> TestResult {
    let mut test = Fixture::with_lookups(&[])?;
    let first = test.partition;
    test.partition = open_year(&mut test.engine, 2027)?;
    test.record_rows(SUPERVISOR, &[row("popa", "")])?;
    test.record_rows(SUBMISSION, &[row("8", "ion")])?;
    test.partition = first;
    test.record_rows(STUDENT, &[row("ion", "popa")])?;
    test.record_rows(SUBMISSION, &[row("7", "ion")])?;
    let run = test.start()?;
    assert_eq!(test.pack(run)?, [["ion", "7", "-"]]);
    Ok(())
}

#[test]
fn derived_facts_that_do_not_count_are_not_damage() -> TestResult {
    let mut schema = kinds()?;
    let mark = schema.add_rule("mark", ImplementationVersion(1))?;
    schema.add_output(mark, GRADE, Cardinality::Many)?;
    schema.add_anchor(mark, "Submission", SUBMISSION)?;
    let report = schema.add_rule("report", ImplementationVersion(1))?;
    schema.add_output(report, PACKAGE, Cardinality::One)?;
    schema.add_anchor(report, "Student", STUDENT)?;
    let grade = schema.add_lookup(report, "Grade", GRADE)?;
    schema.add_condition(report, grade, equals_input(OTHER, STUDENT_INPUT, KEY))?;
    let mut test = Fixture::with_schema(schema)?;
    test.record_rows(STUDENT, &[row("ion", "")])?;
    test.record_rows(SUBMISSION, &[row("omitted", ""), row("orphan", "")])?;
    let run = test.start()?;
    let mark_all = |test: &mut Fixture, has_grade: bool| -> TestResult {
        let mut chunk = test.require_claim(run, mark)?;
        for (name, attempt) in named_attempts(&chunk)? {
            let grades = [row(&name, "ion")];
            let grades = if has_grade { &grades[..] } else { &[] };
            chunk.complete(attempt, &test.rows(GRADE, grades)?)?;
        }
        test.finish(&mut chunk)?;
        Ok(())
    };
    mark_all(&mut test, true)?;
    assert_eq!(test.counts(run, report)?.several_found, 1);

    // `keys_read` shows "-" for the third input, which this rule does not have.
    // One job no longer outputs its grade, and the other lost its anchor.
    test.retract(SUBMISSION, "orphan")?;
    test.record_rows(SUBMISSION, &[row("omitted", "changed")])?;
    mark_all(&mut test, false)?;
    // The user entered a grade and withdrew it.
    let mut changes = ChangeSet::new(test.engine.schema());
    changes.add_manual_entries(&test.rows(GRADE, &[row("typed", "ion")])?, "")?;
    test.engine.save(test.partition, &changes, NOW, &NEVER)?;
    assert_eq!(
        keys_read(&test.require_claim(run, report)?, 0)?,
        ["ion", "typed", "-"]
    );
    test.engine.cancel_run(run, NOW)?;
    test.withdraw(GRADE, "typed")?;

    let run = test.start()?;
    assert_eq!(
        keys_read(&test.require_claim(run, report)?, 0)?,
        ["ion", "-", "-"]
    );
    Ok(())
}

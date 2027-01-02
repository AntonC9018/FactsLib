//! Frontiers that only have the jobs downstream or upstream of some facts.

use facts_core::{Closure, Direction, FailedJobs};

use super::lookups::{
    AT, GRADE, KEY, OTHER, PACKAGE, Row, STUDENT, SUBMISSION, SUPERVISOR, equals_input, kinds, row,
};
use super::*;

const ASSIGN: RuleId = RuleId(0);
const PACK: RuleId = RuleId(1);
const ZIP: RuleId = RuleId(2);

/// The input of `pack`.
const SUBMISSION_ANCHOR: InputId = InputId(0);

/// `assign` gives each student a supervisor with the same key. `pack` makes a package of each
/// submission and the supervisor of its student. `zip` makes one grade of all packages.
fn schema() -> Result<Schema, Box<dyn Error>> {
    let mut schema = kinds()?;
    let assign = schema.add_rule("assign", ImplementationVersion(1))?;
    schema.add_output(assign, SUPERVISOR, Cardinality::One)?;
    schema.add_anchor(assign, "Student", STUDENT)?;
    let pack = schema.add_rule("pack", ImplementationVersion(1))?;
    schema.add_output(pack, PACKAGE, Cardinality::One)?;
    schema.add_anchor(pack, "Submission", SUBMISSION)?;
    let supervisor = schema.add_lookup(pack, "Supervisor", SUPERVISOR)?;
    let of_student = equals_input(KEY, SUBMISSION_ANCHOR, OTHER);
    schema.add_condition(pack, supervisor, of_student)?;
    let zip = schema.add_rule("zip", ImplementationVersion(1))?;
    schema.add_output(zip, GRADE, Cardinality::One)?;
    schema.add_lookup_set(zip, "Packages", PACKAGE)?;
    Ok(schema)
}

/// Where a closure starts, such as `(Direction::Upstream, GRADE, &["all"])`.
type Start<'a> = (Direction, KindId, &'a [&'a str]);

const EVERYTHING: Start<'_> = (Direction::Upstream, GRADE, &["all"]);

impl Fixture {
    /// Ion and Ana are students. Ion has the submissions `i1` and `i2`, and Ana has `a1`.
    fn with_submissions() -> Result<Self, Box<dyn Error>> {
        let mut test = Self::with_schema(schema()?)?;
        test.record_rows(STUDENT, &[row("ion", ""), row("ana", "")])?;
        let submissions = [row("i1", "ion"), row("i2", "ion"), row("a1", "ana")];
        test.record_rows(SUBMISSION, &submissions)?;
        Ok(test)
    }

    /// The same after all jobs ran.
    fn with_grades() -> Result<Self, Box<dyn Error>> {
        let mut test = Self::with_submissions()?;
        let run = test.start()?;
        for (rule, output) in [(ASSIGN, SUPERVISOR), (PACK, PACKAGE), (ZIP, GRADE)] {
            let mut frontier = test.frontier(run, rule)?;
            test.run_frontier(&mut frontier, output, "")?;
        }
        test.end(run)?;
        Ok(test)
    }

    /// Records facts with a new note.
    fn change(&mut self, kind: KindId, facts: &[(&str, &str)]) -> TestResult {
        let with_note = |&(key, other)| Row {
            note: "new",
            ..row(key, other)
        };
        let rows: Vec<_> = facts.iter().map(with_note).collect();
        self.record_rows(kind, &rows)
    }

    fn frontier_in(
        &mut self,
        run: RunId,
        rule: RuleId,
        (direction, kind, names): Start<'_>,
    ) -> Result<Frontier, Box<dyn Error>> {
        let start_keys = self.keys(kind, names)?;
        let options = FrontierOptions {
            closure: Some(Closure {
                start_keys: &start_keys,
                direction,
            }),
            // So that all jobs show, whatever happened to them.
            failed_jobs: FailedJobs::Include,
            ..FrontierOptions::default()
        };
        Ok(self.frontier_with(run, rule, &options)?)
    }

    /// Runs all jobs of a rule in a closure. Returns their names.
    fn run_in(
        &mut self,
        run: RunId,
        (rule, output): (RuleId, KindId),
        start: Start<'_>,
    ) -> Result<Vec<String>, Box<dyn Error>> {
        let mut frontier = self.frontier_in(run, rule, start)?;
        self.run_frontier(&mut frontier, output, "new")
    }

    /// Runs all jobs of a frontier. Each outputs a fact with its own name. Returns their names, which is
    /// `all` for the job of `zip`.
    fn run_frontier(
        &mut self,
        frontier: &mut Frontier,
        output: KindId,
        other: &str,
    ) -> Result<Vec<String>, Box<dyn Error>> {
        let Some(mut chunk) = self.engine.claim(frontier, 100, NOW, &NEVER)? else {
            return Ok(Vec::new());
        };
        let jobs = if output == GRADE {
            let job = chunk.jobs().first().ok_or("no job")?;
            vec![("all".to_owned(), job.attempt)]
        } else {
            named_attempts(&chunk)?
        };
        for (name, attempt) in &jobs {
            chunk.complete(*attempt, &self.rows(output, &[row(name, other)])?)?;
        }
        self.finish(&mut chunk)?;
        let mut names: Vec<String> = jobs.into_iter().map(|(name, _)| name).collect();
        names.sort();
        Ok(names)
    }

    /// How many jobs of each rule are in a closure, whatever their states.
    fn sizes(&mut self, run: RunId, start: Start<'_>) -> Result<[u32; 3], Box<dyn Error>> {
        let mut sizes = [0; 3];
        for (size, rule) in sizes.iter_mut().zip([ASSIGN, PACK, ZIP]) {
            let counts = self.frontier_in(run, rule, start)?.counts();
            let by_state = [
                counts.to_run,
                counts.unchanged,
                counts.blocked,
                counts.up_to_date,
            ];
            *size = by_state.iter().sum();
        }
        Ok(sizes)
    }
}

#[test]
fn downstream_has_only_what_is_made_from_the_facts() -> TestResult {
    let mut test = Fixture::with_submissions()?;
    let run = test.start()?;
    let ion = (Direction::Downstream, STUDENT, &["ion"][..]);

    // Before the supervisor is there, nothing leads from the student to the packages.
    assert_eq!(test.sizes(run, ion)?, [1, 0, 0]);
    assert_eq!(test.run_in(run, (ASSIGN, SUPERVISOR), ion)?, ["ion"]);
    assert_eq!(test.run_in(run, (PACK, PACKAGE), ion)?, ["i1", "i2"]);
    assert_eq!(test.run_in(run, (ZIP, GRADE), ion)?, ["all"]);
    assert_eq!(test.names(PACKAGE)?, ["i1", "i2"]);

    let several = (Direction::Downstream, SUBMISSION, &["a1", "i1", "a1"][..]);
    assert_eq!(test.sizes(run, several)?, [0, 2, 1]);
    let output = (Direction::Downstream, PACKAGE, &["i2"][..]);
    assert_eq!(test.sizes(run, output)?, [0, 0, 1]);
    Ok(())
}

#[test]
fn upstream_has_only_what_the_facts_were_made_from() -> TestResult {
    let mut test = Fixture::with_grades()?;
    let run = test.start()?;
    assert_eq!(test.sizes(run, EVERYTHING)?, [2, 3, 1]);
    let package = (Direction::Upstream, PACKAGE, &["i1"][..]);
    assert_eq!(test.sizes(run, package)?, [1, 1, 0]);
    let recorded = (Direction::Upstream, SUBMISSION, &["i1"][..]);
    assert_eq!(test.sizes(run, recorded)?, [0, 0, 0]);

    test.change(SUBMISSION, &[("i1", "ion"), ("i2", "ion"), ("a1", "ana")])?;
    assert_eq!(test.run_in(run, (PACK, PACKAGE), package)?, ["i1"]);
    Ok(())
}

#[test]
fn upstream_has_what_a_job_would_read_now() -> TestResult {
    let mut test = Fixture::with_grades()?;
    let run = test.start()?;
    test.record_rows(SUBMISSION, &[row("i1", "ana")])?;

    // It was made from the supervisor of Ion, and would be made from that of Ana.
    let package = (Direction::Upstream, PACKAGE, &["i1"][..]);
    assert_eq!(test.sizes(run, package)?, [2, 1, 0]);
    Ok(())
}

#[test]
fn damage_that_hides_what_a_job_reads_is_found_upstream() -> TestResult {
    let mut test = Fixture::with_submissions()?;
    let run = test.start()?;
    let mut frontier = test.frontier(run, ASSIGN)?;
    test.run_frontier(&mut frontier, SUPERVISOR, "")?;
    let mut frontier = test.frontier(run, PACK)?;
    test.run_frontier(&mut frontier, PACKAGE, "")?;

    // No search finds the supervisors now.
    let hidden = Connection::open(test.file.path_str()?)?.execute(
        "UPDATE facts_k2_versions SET p0_fp = zeroblob(length(p0_fp))",
        [],
    )?;
    assert_eq!(hidden, 2);
    let found = test.frontier_in(run, ASSIGN, (Direction::Upstream, PACKAGE, &["i1"]));
    assert!(message(found).contains("damaged"));
    Ok(())
}

#[test]
fn facts_that_are_not_there_reach_nothing() -> TestResult {
    let mut test = Fixture::with_grades()?;
    let run = test.start()?;
    for direction in [Direction::Downstream, Direction::Upstream] {
        for names in [&["unknown"][..], &[]] {
            for kind in [SUBMISSION, PACKAGE] {
                assert_eq!(test.sizes(run, (direction, kind, names))?, [0, 0, 0]);
            }
        }
    }
    Ok(())
}

#[test]
fn what_was_made_from_a_retracted_fact_is_downstream_of_it() -> TestResult {
    let mut test = Fixture::with_grades()?;
    let run = test.start()?;
    test.retract(SUBMISSION, "i1")?;
    let submission = (Direction::Downstream, SUBMISSION, &["i1"][..]);
    assert_eq!(test.sizes(run, submission)?, [0, 0, 1]);

    test.retract(SUBMISSION, "i2")?;
    // Only packages of jobs that are gone lead from the student to the grade.
    let student = (Direction::Downstream, STUDENT, &["ion"][..]);
    assert_eq!(test.sizes(run, student)?, [1, 0, 1]);
    assert_eq!(test.sizes(run, EVERYTHING)?, [2, 1, 1]);
    assert_eq!(test.run_in(run, (ZIP, GRADE), student)?, ["all"]);
    assert_eq!(test.sizes(run, student)?, [1, 0, 0]);
    assert_eq!(test.sizes(run, EVERYTHING)?, [1, 1, 1]);
    Ok(())
}

#[test]
fn what_was_made_from_an_old_result_is_still_downstream() -> TestResult {
    let mut test = Fixture::with_grades()?;
    let run = test.start()?;
    test.record_rows(SUBMISSION, &[row("i1", "ana"), row("i2", "ana")])?;
    let ion = (Direction::Downstream, STUDENT, &["ion"][..]);
    assert_eq!(test.run_in(run, (PACK, PACKAGE), ion)?, ["i1", "i2"]);

    // The packages are no longer made from Ion, but the grade has not caught up with that.
    assert_eq!(test.run_in(run, (ZIP, GRADE), ion)?, ["all"]);
    assert_eq!(test.sizes(run, ion)?, [1, 0, 0]);
    Ok(())
}

#[test]
fn a_job_outside_a_closure_still_blocks() -> TestResult {
    let mut test = Fixture::with_grades()?;
    let run = test.start()?;
    test.change(STUDENT, &[("ion", "")])?;
    test.change(SUBMISSION, &[("i1", "ion"), ("i2", "ion")])?;
    for start in [
        (Direction::Downstream, SUBMISSION, &["i1"][..]),
        (Direction::Upstream, PACKAGE, &["i1"]),
    ] {
        let counts = test.frontier_in(run, PACK, start)?.counts();
        assert_eq!((counts.blocked, counts.to_run), (1, 0));
    }
    Ok(())
}

#[test]
fn a_closure_starts_only_at_keys_of_facts() -> TestResult {
    let mut test = Fixture::with_grades()?;
    let run = test.start()?;
    let mut with_value = test.keys(SUBMISSION, &["i1"])?;
    with_value.set(AT, Value::Integer(1))?;
    let mut partition = FactBatch::new(test.engine.schema());
    partition.add(RowKind::PartitionKey)?;
    partition.set(KEY, Value::Integer(2026))?;
    let other_schema = FactBatch::new(&Arc::new(kinds()?));

    let mut messages = Vec::new();
    for start_keys in [with_value, partition, other_schema] {
        for direction in [Direction::Downstream, Direction::Upstream] {
            let closure = Some(Closure {
                start_keys: &start_keys,
                direction,
            });
            let options = FrontierOptions {
                closure,
                ..FrontierOptions::default()
            };
            messages.push(message(test.frontier_with(run, ZIP, &options)));
        }
    }
    messages.dedup();
    assert_eq!(
        messages,
        [
            "row 0 of kind 'submission' must have only a key, but sets property 'at'",
            "row 0 is a partition key, expected a fact kind",
            "key schema does not match engine schema",
        ]
    );
    Ok(())
}

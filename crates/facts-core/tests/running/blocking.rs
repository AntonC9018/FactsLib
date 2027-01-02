//! Which unfinished jobs block others, and which failed jobs are tried again.

use facts_core::{BlockingJobs, Detail, FailedJobs, JobQuery, JobStates};

use super::job_queries::first_page;
use super::lookups::{
    GRADE, KEY, PACKAGE, STUDENT, STUDENT_INPUT, SUBMISSION, SUPERVISOR, equals_input, kinds, row,
};
use super::*;

const ENROL: RuleId = RuleId(0);
const PACK: RuleId = RuleId(1);
const ZIP: RuleId = RuleId(2);

/// What `zip` looks up.
const PACKAGES: InputId = InputId(0);

const ALL: [(BlockingJobs, &str); 4] = [
    (BlockingJobs::OF_CURRENT_FACTS, "current"),
    (BlockingJobs::CAN_ADD_FACTS, "can add"),
    (BlockingJobs::FAILED, "failed"),
    (BlockingJobs::MISSING_FACT, "missing"),
];

/// `enrol` makes a student of each submission, and `pack` a package of each student, which needs the
/// supervisor with the same key. `zip` makes one grade of all packages.
fn schema() -> Result<Schema, Box<dyn Error>> {
    let mut schema = kinds()?;
    let enrol = schema.add_rule("enrol", ImplementationVersion(1))?;
    schema.add_output(enrol, STUDENT, Cardinality::One)?;
    schema.add_anchor(enrol, "Submission", SUBMISSION)?;
    let pack = schema.add_rule("pack", ImplementationVersion(1))?;
    schema.add_output(pack, PACKAGE, Cardinality::One)?;
    schema.add_anchor(pack, "Student", STUDENT)?;
    let supervisor = schema.add_lookup(pack, "Supervisor", SUPERVISOR)?;
    schema.add_condition(pack, supervisor, equals_input(KEY, STUDENT_INPUT, KEY))?;
    schema.block_if_missing(pack, supervisor)?;
    let zip = schema.add_rule("zip", ImplementationVersion(1))?;
    schema.add_output(zip, GRADE, Cardinality::One)?;
    schema.add_lookup_set(zip, "Packages", PACKAGE)?;
    Ok(schema)
}

fn blocked_by(blocked_by: BlockingJobs) -> FrontierOptions<'static> {
    FrontierOptions {
        blocked_by,
        ..FrontierOptions::default()
    }
}

fn with_failed(failed_jobs: FailedJobs) -> FrontierOptions<'static> {
    FrontierOptions {
        failed_jobs,
        ..FrontierOptions::default()
    }
}

impl Fixture {
    /// Runs all jobs of a rule that can run. Each outputs a fact with its own name, except those that
    /// fail.
    fn run_all(
        &mut self,
        run: RunId,
        rule: RuleId,
        output: KindId,
        failing: &[&str],
    ) -> TestResult {
        let mut chunk = self.require_claim(run, rule)?;
        for (name, attempt) in named_attempts(&chunk)? {
            if failing.contains(&name.as_str()) {
                chunk.fail(attempt, "broken", "")?;
            } else {
                chunk.complete(attempt, &self.rows(output, &[row(&name, "")])?)?;
            }
        }
        self.finish(&mut chunk)?;
        Ok(())
    }

    fn zip(&mut self, run: RunId) -> TestResult {
        let mut chunk = self.require_claim(run, ZIP)?;
        let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
        chunk.complete(attempt, &self.rows(GRADE, &[row("all", "")])?)?;
        assert_eq!(self.finish(&mut chunk)?, accepted(1));
        Ok(())
    }

    /// Which flags block the only job of `zip`, such as `current, failed`.
    fn what_blocks_zip(&mut self, run: RunId) -> Result<String, Box<dyn Error>> {
        let mut found = Vec::new();
        for (flag, name) in ALL {
            let counts = self.frontier_with(run, ZIP, &blocked_by(flag))?.counts();
            assert_ne!(counts.blocked, counts.to_run);
            if counts.blocked == 1 {
                found.push(name);
            }
        }
        Ok(found.join(", "))
    }
}

#[test]
fn each_flag_waits_for_other_jobs() -> TestResult {
    let mut test = Fixture::with_schema(schema()?)?;
    let run = test.start()?;
    assert_eq!(test.what_blocks_zip(run)?, "");

    // No package comes from this submission yet, nor is there a job that would make it.
    test.record_rows(SUBMISSION, &[row("ion", ""), row("ana", "")])?;
    assert_eq!(test.what_blocks_zip(run)?, "can add");
    test.run_all(run, ENROL, STUDENT, &["ion"])?;
    assert_eq!(test.what_blocks_zip(run)?, "failed, missing");
    test.record_rows(SUPERVISOR, &[row("ana", "")])?;
    assert_eq!(test.what_blocks_zip(run)?, "can add, failed");
    test.run_all(run, PACK, PACKAGE, &["ana"])?;
    assert_eq!(test.what_blocks_zip(run)?, "failed");
    test.end(run)?;

    // A failure of an earlier run is still one.
    let run = test.start()?;
    assert_eq!(test.what_blocks_zip(run)?, "failed");
    test.run_all(run, ENROL, STUDENT, &[])?;
    assert_eq!(test.what_blocks_zip(run)?, "failed, missing");
    test.record_rows(SUPERVISOR, &[row("ion", "")])?;
    test.run_all(run, PACK, PACKAGE, &[])?;
    assert_eq!(test.what_blocks_zip(run)?, "");
    Ok(())
}

#[test]
fn a_job_behind_a_stuck_one_is_stuck_too() -> TestResult {
    let mut test = Fixture::with_schema(schema()?)?;
    test.record_rows(SUBMISSION, &[row("ion", "")])?;
    test.record_rows(SUPERVISOR, &[row("ion", "")])?;
    let run = test.start()?;
    test.run_all(run, ENROL, STUDENT, &[])?;
    test.run_all(run, PACK, PACKAGE, &[])?;
    test.record_rows(SUBMISSION, &[row("ion", "changed")])?;

    // The package is still there, but may change.
    assert_eq!(test.what_blocks_zip(run)?, "current, can add");
    test.run_all(run, ENROL, STUDENT, &["ion"])?;
    assert_eq!(test.what_blocks_zip(run)?, "current, failed");

    test.record_rows(SUPERVISOR, &[row("ion", "changed")])?;
    assert_eq!(test.what_blocks_zip(run)?, "current, failed");
    test.retract(SUPERVISOR, "ion")?;
    assert_eq!(test.what_blocks_zip(run)?, "current, failed, missing");
    Ok(())
}

#[test]
fn nothing_blocks_with_no_flags() -> TestResult {
    let mut test = Fixture::with_schema(schema()?)?;
    test.record_rows(SUBMISSION, &[row("ion", ""), row("ana", "")])?;
    test.record_rows(SUPERVISOR, &[row("ion", "")])?;
    let run = test.start()?;
    test.run_all(run, ENROL, STUDENT, &[])?;
    test.run_all(run, PACK, PACKAGE, &[])?;
    test.record_rows(SUBMISSION, &[row("ion", "changed")])?;

    let options = blocked_by(BlockingJobs::NONE);
    assert_eq!(
        test.frontier_with(run, ZIP, &options)?.counts(),
        JobCounts {
            to_run: 1,
            ..JobCounts::default()
        }
    );
    // The conditions of the rule still block.
    test.record_rows(SUPERVISOR, &[row("ion", "changed")])?;
    assert_eq!(
        test.frontier_with(run, PACK, &options)?.counts(),
        JobCounts {
            to_run: 1,
            blocked: 1,
            ..JobCounts::default()
        }
    );
    Ok(())
}

#[test]
fn a_rule_adds_what_blocks_its_jobs() -> TestResult {
    let mut schema = schema()?;
    schema.block_by(ZIP, PACKAGES, BlockingJobs::NONE)?;
    schema.block_by(ZIP, PACKAGES, BlockingJobs::CAN_ADD_FACTS)?;
    schema.block_by(ZIP, PACKAGES, BlockingJobs::MISSING_FACT)?;
    let mut test = Fixture::with_schema(schema)?;
    test.record_rows(SUBMISSION, &[row("ion", "")])?;
    let run = test.start()?;

    let counts = |test: &mut Fixture, flags| -> Result<_, EngineError> {
        Ok(test.frontier_with(run, ZIP, &blocked_by(flags))?.counts())
    };
    assert_eq!(counts(&mut test, BlockingJobs::NONE)?.blocked, 1);
    test.run_all(run, ENROL, STUDENT, &[])?;
    assert_eq!(counts(&mut test, BlockingJobs::NONE)?.blocked, 1);
    test.record_rows(SUPERVISOR, &[row("ion", "")])?;
    test.run_all(run, PACK, PACKAGE, &["ion"])?;
    assert_eq!(counts(&mut test, BlockingJobs::NONE)?.to_run, 1);
    assert_eq!(counts(&mut test, BlockingJobs::FAILED)?.blocked, 1);
    Ok(())
}

#[test]
fn a_query_shows_that_a_job_waits_for_more_facts() -> TestResult {
    let mut schema = schema()?;
    schema.block_by(ZIP, PACKAGES, BlockingJobs::CAN_ADD_FACTS)?;
    let mut test = Fixture::with_schema(schema)?;
    let states = |test: &mut Fixture| -> Result<_, Box<dyn Error>> {
        let query = JobQuery {
            rule: Some(ZIP),
            states: JobStates::STALE | JobStates::UP_TO_DATE,
            filter: None,
            detail: Detail::Summary,
        };
        let page = test.engine.jobs(test.partition, &query, &first_page(10))?;
        Ok(page.jobs.first().ok_or("no job")?.states)
    };
    test.record_rows(SUBMISSION, &[row("ion", "")])?;
    assert_eq!(
        states(&mut test)?,
        JobStates::STALE | JobStates::BLOCKED_BY_JOB_ABOVE
    );
    test.retract(SUBMISSION, "ion")?;
    assert_eq!(states(&mut test)?, JobStates::STALE);

    // A job that is up to date stays so.
    let run = test.start()?;
    test.zip(run)?;
    test.record_rows(SUBMISSION, &[row("ion", "")])?;
    assert_eq!(states(&mut test)?, JobStates::UP_TO_DATE);
    Ok(())
}

#[test]
fn a_job_that_waits_for_a_failed_one_cannot_add_facts() -> TestResult {
    let mut schema = kinds()?;
    let assign = schema.add_rule("assign", ImplementationVersion(1))?;
    schema.add_output(assign, SUPERVISOR, Cardinality::One)?;
    schema.add_anchor(assign, "Submission", SUBMISSION)?;
    let pack = schema.add_rule("pack", ImplementationVersion(1))?;
    schema.add_output(pack, PACKAGE, Cardinality::One)?;
    schema.add_anchor(pack, "Student", STUDENT)?;
    let supervisors = schema.add_lookup_set(pack, "Supervisors", SUPERVISOR)?;
    schema.block_by(pack, supervisors, BlockingJobs::FAILED)?;
    let zip = schema.add_rule("zip", ImplementationVersion(1))?;
    schema.add_output(zip, GRADE, Cardinality::One)?;
    schema.add_lookup_set(zip, "Packages", PACKAGE)?;
    let mut test = Fixture::with_schema(schema)?;
    test.record_rows(SUBMISSION, &[row("ion", "")])?;
    test.record_rows(STUDENT, &[row("ion", "")])?;
    let run = test.start()?;

    assert_eq!(test.what_blocks_zip(run)?, "can add");
    test.run_all(run, assign, SUPERVISOR, &["ion"])?;
    assert_eq!(test.counts(run, pack)?.blocked, 1);
    assert_eq!(test.what_blocks_zip(run)?, "failed");
    Ok(())
}

#[test]
fn failed_jobs_are_tried_again_as_asked() -> TestResult {
    let mut test = Fixture::with_schema(schema()?)?;
    test.record_rows(SUBMISSION, &[row("ion", ""), row("ana", "")])?;
    let run = test.start()?;
    test.run_all(run, ENROL, STUDENT, &["ion"])?;
    let counts = |test: &mut Fixture, run, failed_jobs| -> Result<_, EngineError> {
        let options = with_failed(failed_jobs);
        let counts = test.frontier_with(run, ENROL, &options)?.counts();
        assert_eq!(counts.to_run + counts.failed_before + counts.up_to_date, 2);
        Ok((counts.to_run, counts.failed_before))
    };
    assert_eq!(
        counts(&mut test, run, FailedJobs::ExcludeFailedInRun)?,
        (0, 1)
    );
    assert_eq!(
        counts(&mut test, run, FailedJobs::ExcludeAllFailed)?,
        (0, 1)
    );
    assert_eq!(counts(&mut test, run, FailedJobs::Include)?, (1, 0));
    test.end(run)?;

    let run = test.start()?;
    assert_eq!(
        counts(&mut test, run, FailedJobs::ExcludeFailedInRun)?,
        (1, 0)
    );
    assert_eq!(
        counts(&mut test, run, FailedJobs::ExcludeAllFailed)?,
        (0, 1)
    );
    // Another input gives it another chance.
    test.record_rows(SUBMISSION, &[row("ion", "changed")])?;
    assert_eq!(
        counts(&mut test, run, FailedJobs::ExcludeAllFailed)?,
        (1, 0)
    );
    Ok(())
}

#[test]
fn a_frontier_with_failed_jobs_tries_each_once() -> TestResult {
    let mut test = Fixture::with_schema(schema()?)?;
    test.record_rows(SUBMISSION, &[row("ion", ""), row("ana", "")])?;
    let run = test.start()?;
    test.run_all(run, ENROL, STUDENT, &["ion", "ana"])?;

    let options = with_failed(FailedJobs::Include);
    for _ in 0..2 {
        let mut frontier = test.frontier_with(run, ENROL, &options)?;
        let mut tried = Vec::new();
        while let Some(mut chunk) = test.engine.claim(&mut frontier, 1, NOW, &NEVER)? {
            for (name, attempt) in named_attempts(&chunk)? {
                chunk.fail(attempt, "broken", "")?;
                tried.push(name);
            }
            test.finish(&mut chunk)?;
        }
        assert_eq!(tried, ["ion", "ana"]);
    }
    Ok(())
}

#[test]
fn only_a_failure_counts_as_failed_in_another_run() -> TestResult {
    let mut test = Fixture::with_schema(schema()?)?;
    test.record_rows(SUBMISSION, &[row("ion", "")])?;
    let run = test.start()?;
    let mut chunk = test.require_claim(run, ENROL)?;
    test.engine.finish_chunk(&mut chunk, true, NOW)?;
    let options = with_failed(FailedJobs::ExcludeAllFailed);
    assert_eq!(
        test.frontier_with(run, ENROL, &options)?
            .counts()
            .failed_before,
        1
    );
    test.end(run)?;
    let run = test.start()?;
    assert_eq!(test.frontier_with(run, ENROL, &options)?.counts().to_run, 1);
    Ok(())
}

#[test]
fn an_anchor_cannot_declare_blocking_jobs() -> TestResult {
    let result = schema()?.block_by(PACK, STUDENT_INPUT, BlockingJobs::CAN_ADD_FACTS);
    assert!(message(result).contains("is an anchor"));
    Ok(())
}

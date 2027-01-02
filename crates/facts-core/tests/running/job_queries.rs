//! The states of jobs, and why they are in them.

use facts_core::{
    Detail, Filter, Fingerprint, InputChange, JobCursor, JobPage, JobQuery, JobReference,
    JobStates, JobStatus, MatchBlocks, PageRequest, RowPosition, StaleReasons,
};

use super::lookups::{
    GRADE, KEY, OTHER, PACK, PACKAGE, STUDENT, STUDENT_INPUT, SUBMISSION, SUPERVISOR, equals_input,
    kinds, row,
};
use super::sets::{GATHER, of_submissions};
use super::*;

type Batches = [(KindId, FactBatch)];

pub(super) fn first_page<C>(max_rows: u32) -> PageRequest<'static, C> {
    PageRequest {
        after: None,
        max_rows,
        cancelled: &NEVER,
    }
}

pub(super) fn named(name: &str) -> Result<Filter, Box<dyn Error>> {
    let name = Fingerprint::of(Value::Text(name)).ok_or("no fingerprint")?;
    Ok(Filter::Equals(NAME, Some(name)))
}

pub(super) fn text_at(
    batches: &Batches,
    position: RowPosition,
    property: PropertyId,
) -> Result<String, Box<dyn Error>> {
    let (_, facts) = batches.get(position.batch).ok_or("no batch")?;
    text(facts, position.row, property)
}

/// Such as `split a`.
pub(super) fn job_text(
    schema: &Schema,
    job: JobReference,
    keys: &Batches,
) -> Result<String, Box<dyn Error>> {
    let rule = schema.rule(job.rule).ok_or("no rule")?;
    Ok(match job.key {
        Some(key) => format!("{} {}", rule.name, text_at(keys, key, NAME)?),
        None => rule.name.clone(),
    })
}

/// Such as `never ran, rerun`.
pub(super) fn reasons_text(reasons: StaleReasons) -> String {
    let reasons = [
        (reasons.never_ran, "never ran"),
        (reasons.inputs_changed, "inputs"),
        (reasons.implementation_version_changed, "version"),
        (reasons.latest_attempt_not_accepted, "not accepted"),
        (reasons.rerun_requested, "rerun"),
    ];
    let found = reasons.into_iter().filter(|(is_one, _)| *is_one);
    let found: Vec<&str> = found.map(|(_, name)| name).collect();
    found.join(", ")
}

/// Such as `Pdf a: old -> new`, or `Pdf a: gone`.
pub(super) fn change_text(
    schema: &Schema,
    rule: RuleId,
    change: &InputChange,
    facts: &Batches,
) -> Result<String, Box<dyn Error>> {
    let rule = schema.rule(rule).ok_or("no rule")?;
    let input = &rule.input(change.input).ok_or("no input")?.name;
    let is_same_kind = |position: RowPosition| -> Result<(), Box<dyn Error>> {
        let (kind, _) = facts.get(position.batch).ok_or("no batch")?;
        assert_eq!(
            Some(*kind),
            rule.input(change.input).map(|input| input.kind)
        );
        Ok(())
    };
    for position in [change.before, change.after].into_iter().flatten() {
        is_same_kind(position)?;
    }
    Ok(match (change.before, change.after) {
        (Some(before), Some(after)) => format!(
            "{input} {}: {} -> {}",
            text_at(facts, after, NAME)?,
            text_at(facts, before, TEXT)?,
            text_at(facts, after, TEXT)?
        ),
        (Some(before), None) => format!("{input} {}: gone", text_at(facts, before, NAME)?),
        (None, Some(after)) => format!("{input} {}: new", text_at(facts, after, NAME)?),
        (None, None) => return Err("a change without facts".into()),
    })
}

fn states_text(states: JobStates) -> String {
    let all = [
        (JobStates::UP_TO_DATE, "up to date"),
        (JobStates::POTENTIALLY_AFFECTED, "affected"),
        (JobStates::STALE, "stale"),
        (JobStates::FAILED, "failed"),
        (JobStates::BLOCKED_BY_MISSING_FACT, "missing fact"),
        (JobStates::BLOCKED_BY_JOB_ABOVE, "job above"),
    ];
    let found = all.into_iter().filter(|(state, _)| states.contains(*state));
    let found: Vec<&str> = found.map(|(_, name)| name).collect();
    found.join(", ")
}

fn all() -> JobStates {
    JobStates::UP_TO_DATE | JobStates::POTENTIALLY_AFFECTED | JobStates::STALE
}

impl Fixture {
    fn job_page(
        &mut self,
        query: &JobQuery<'_>,
        page: &PageRequest<'_, JobCursor>,
    ) -> Result<JobPage, EngineError> {
        self.engine.jobs(self.partition, query, page)
    }

    /// All jobs of a rule, or of all rules, in some of the states. Each is given with its states and
    /// reasons.
    fn jobs(
        &mut self,
        rule: Option<RuleId>,
        states: JobStates,
    ) -> Result<Vec<String>, Box<dyn Error>> {
        let query = JobQuery {
            rule,
            states,
            filter: None,
            detail: Detail::Summary,
        };
        let page = self.job_page(&query, &first_page(100))?;
        page.jobs
            .iter()
            .map(|job| {
                let mut text = self.status_text(job, &page)?;
                let reasons = reasons_text(job.reasons);
                if !reasons.is_empty() {
                    text = format!("{text} ({reasons})");
                }
                Ok(text)
            })
            .collect()
    }

    fn status_text(&self, job: &JobStatus, page: &JobPage) -> Result<String, Box<dyn Error>> {
        let name = job_text(self.engine.schema(), job.job, &page.keys)?;
        Ok(format!("{name}: {}", states_text(job.states)))
    }

    /// What changed, what is missing and the jobs above, for the jobs that have any of these.
    fn causes(&mut self, rule: RuleId) -> Result<Vec<String>, Box<dyn Error>> {
        let query = JobQuery {
            rule: Some(rule),
            states: all(),
            filter: None,
            detail: Detail::Full,
        };
        let page = self.job_page(&query, &first_page(100))?;
        let schema = self.engine.schema();
        let mut causes = Vec::new();
        for job in &page.jobs {
            let name = job_text(schema, job.job, &page.keys)?;
            for change in &job.changes {
                let change = change_text(schema, rule, change, &page.facts)?;
                causes.push(format!("{name}: {change}"));
            }
            for missing in &job.missing_inputs {
                let declared = schema.rule(rule).and_then(|rule| rule.input(missing.input));
                let facts = missing
                    .facts_without_match
                    .iter()
                    .map(|fact| text_at(&page.keys, *fact, KEY))
                    .collect::<Result<Vec<_>, _>>()?;
                let input = &declared.ok_or("no input")?.name;
                causes.push(format!("{name}: no {input} for [{}]", facts.join(" ")));
            }
            for above in &job.jobs_above {
                let above = job_text(schema, *above, &page.keys)?;
                causes.push(format!("{name}: after {above}"));
            }
        }
        Ok(causes)
    }
}

#[test]
fn jobs_have_states_and_reasons() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "old"), ("b", "")])?;
    assert_eq!(
        test.jobs(None, all())?,
        [
            "split a: stale (never ran)",
            "split b: stale (never ran)",
            "summary: stale (never ran)",
        ]
    );

    let run = test.start()?;
    test.split(run)?;
    assert_eq!(
        test.jobs(None, JobStates::STALE)?,
        [
            "classify a/1: stale (never ran)",
            "classify a/2: stale (never ran)",
            "classify b/1: stale (never ran)",
            "classify b/2: stale (never ran)",
            "summary: stale (never ran)",
        ]
    );
    test.classify(run, "title")?;
    test.end(run)?;

    test.record(PDF, &[("a", "new")])?;
    test.retract(PDF, "b")?;
    assert_eq!(
        test.jobs(None, all())?,
        [
            "split a: stale (inputs)",
            "classify a/1: affected",
            "classify a/2: affected",
            "summary: stale (never ran)",
        ]
    );
    assert_eq!(test.causes(SPLIT)?, ["split a: Pdf a: old -> new"]);
    assert_eq!(
        test.causes(CLASSIFY)?,
        ["classify a/1: after split a", "classify a/2: after split a",]
    );

    test.engine = open(sample_schema(2)?, &test.file)?;
    assert_eq!(
        test.jobs(Some(CLASSIFY), all())?,
        [
            "classify a/1: stale, job above (version)",
            "classify a/2: stale, job above (version)",
        ]
    );
    assert_eq!(test.jobs(None, JobStates::BLOCKED_BY_JOB_ABOVE)?.len(), 2);
    assert_eq!(test.jobs(None, JobStates::UP_TO_DATE)?, [""; 0]);
    Ok(())
}

#[test]
fn a_change_back_is_no_reason() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "old")])?;
    let run = test.start()?;
    test.split(run)?;
    test.end(run)?;
    test.record(PDF, &[("a", "new")])?;
    test.record(PDF, &[("a", "old")])?;
    assert_eq!(test.jobs(Some(SPLIT), all())?, ["split a: up to date"]);
    assert_eq!(test.causes(SPLIT)?, [""; 0]);
    Ok(())
}

#[test]
fn a_job_failed_until_something_changes() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "old")])?;
    let run = test.start()?;
    let mut chunk = test.require_claim(run, SPLIT)?;
    for (_, attempt) in named_attempts(&chunk)? {
        chunk.fail(attempt, "broken", "at line 1")?;
    }
    test.finish(&mut chunk)?;
    test.end(run)?;
    assert_eq!(
        test.jobs(Some(SPLIT), JobStates::FAILED)?,
        ["split a: stale, failed (not accepted)"]
    );
    for (detail, details) in [(Detail::Summary, ""), (Detail::Full, "at line 1")] {
        let query = JobQuery {
            rule: None,
            states: JobStates::FAILED,
            filter: None,
            detail,
        };
        let page = test.job_page(&query, &first_page(100))?;
        let failure = page.jobs.first().and_then(|job| job.failure.as_ref());
        let failure = failure.ok_or("no failure")?;
        assert_eq!(
            (failure.message.as_str(), failure.details.as_str()),
            ("broken", details)
        );
    }

    test.record(PDF, &[("a", "new")])?;
    assert_eq!(
        test.jobs(Some(SPLIT), all())?,
        ["split a: stale (inputs, not accepted)"]
    );
    Ok(())
}

#[test]
fn a_rerun_request_is_a_reason_until_a_job_is_accepted() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "")])?;
    let run = test.start()?;
    test.split(run)?;
    test.end(run)?;
    let mut changes = ChangeSet::new(test.engine.schema());
    changes.request_rerun(SPLIT, Some(&test.keys(PDF, &["a"])?), "")?;
    test.engine.save(test.partition, &changes, NOW, &NEVER)?;
    assert_eq!(test.jobs(Some(SPLIT), all())?, ["split a: stale (rerun)"]);
    assert_eq!(test.causes(SPLIT)?, [""; 0]);
    let run = test.start()?;
    test.split(run)?;
    assert_eq!(test.jobs(Some(SPLIT), all())?, ["split a: up to date"]);
    Ok(())
}

#[test]
fn a_lookup_can_be_missing_or_find_something_new() -> TestResult {
    let mut test = Fixture::with_lookups(&[])?;
    test.record_rows(STUDENT, &[row("ion", "pop"), row("ana", "")])?;
    test.record_rows(SUBMISSION, &[row("1", "ana")])?;
    assert_eq!(
        test.jobs(Some(PACK), all())?,
        [
            "pack ion: stale, missing fact (never ran)",
            "pack ana: stale (never ran)",
        ]
    );
    assert_eq!(test.causes(PACK)?, ["pack ion: no Submission for []"]);

    let run = test.start()?;
    let mut chunk = test.require_claim(run, PACK)?;
    for (_, attempt) in named_attempts(&chunk)? {
        chunk.complete(attempt, &test.rows(PACKAGE, &[row("p", "")])?)?;
    }
    test.finish(&mut chunk)?;
    test.end(run)?;
    test.record_rows(SUBMISSION, &[row("1", "ion"), row("2", "ana")])?;
    assert_eq!(
        test.jobs(Some(PACK), all())?,
        ["pack ion: stale (never ran)", "pack ana: stale (inputs)",]
    );
    assert_eq!(
        test.causes(PACK)?,
        [
            "pack ana: Submission 1: gone",
            "pack ana: Submission 2: new"
        ]
    );

    // The job ran before, so the missing fact is the reason, and only what is gone is a change.
    let changes = [row("2", "ion")];
    test.record_rows(SUBMISSION, &changes)?;
    assert_eq!(
        test.jobs(Some(PACK), JobStates::BLOCKED_BY_MISSING_FACT)?,
        ["pack ana: stale, missing fact (inputs)"]
    );
    assert_eq!(
        test.causes(PACK)?,
        [
            "pack ana: Submission 1: gone",
            "pack ana: no Submission for []",
        ]
    );
    Ok(())
}

#[test]
fn several_facts_where_none_was_are_a_reason_without_changes() -> TestResult {
    let mut schema = kinds()?;
    let rule = schema.add_rule("report", ImplementationVersion(1))?;
    schema.add_output(rule, PACKAGE, Cardinality::One)?;
    schema.add_anchor(rule, "Student", STUDENT)?;
    let supervisor = schema.add_lookup(rule, "Supervisor", SUPERVISOR)?;
    let same_office = equals_input(OTHER, STUDENT_INPUT, OTHER);
    schema.add_condition(rule, supervisor, same_office)?;
    let mut test = Fixture::with_schema(schema)?;
    test.record_rows(STUDENT, &[row("ion", "office")])?;
    let run = test.start()?;
    let mut chunk = test.require_claim(run, rule)?;
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
    chunk.complete(attempt, &test.rows(PACKAGE, &[row("p", "")])?)?;
    test.finish(&mut chunk)?;
    test.end(run)?;

    test.record_rows(SUPERVISOR, &[row("a", "office"), row("b", "office")])?;
    assert_eq!(
        test.jobs(Some(rule), all())?,
        ["report ion: stale (inputs)"]
    );
    assert_eq!(test.causes(rule)?, <[String; 0]>::default());
    Ok(())
}

#[test]
fn a_match_tells_which_facts_have_none() -> TestResult {
    let mut test = Fixture::with_match(of_submissions(MatchBlocks::IfUnmatched))?;
    test.record_rows(STUDENT, &[row("ion", "")])?;
    test.record_rows(
        SUBMISSION,
        &[row("1", "ion"), row("2", "ion"), row("3", "ion")],
    )?;
    test.record_rows(GRADE, &[row("g", "2")])?;
    assert_eq!(
        test.jobs(None, all())?,
        ["gather ion: stale, missing fact (never ran)"]
    );
    assert_eq!(test.causes(GATHER)?, ["gather ion: no Grades for [1 3]"]);

    test.record_rows(GRADE, &[row("h", "1"), row("i", "3")])?;
    let run = test.start()?;
    assert_eq!(test.gather(run)?, ["ion | 1 2 3 | g h i"]);
    test.end(run)?;
    test.record_rows(GRADE, &[row("j", "3")])?;
    assert_eq!(test.causes(GATHER)?, ["gather ion: Grades j: new"]);
    Ok(())
}

#[test]
fn jobs_can_be_filtered_by_their_keys() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "old"), ("b", "old")])?;
    let run = test.start()?;
    test.split(run)?;
    test.end(run)?;
    test.record(PDF, &[("b", "new")])?;
    let filter = named("b/2")?;
    let query = JobQuery {
        rule: Some(CLASSIFY),
        states: JobStates::STALE,
        filter: Some(&filter),
        detail: Detail::Full,
    };
    let page = test.job_page(&query, &first_page(100))?;
    let [job] = page.jobs.as_slice() else {
        return Err("expected one job".into());
    };
    // The rules above are not filtered.
    assert_eq!(
        test.status_text(job, &page)?,
        "classify b/2: stale, job above"
    );
    assert_eq!(job.jobs_above.len(), 1);

    let by_text = Filter::Equals(TEXT, Fingerprint::of(Value::Text("old")));
    let queries = [
        (Some(CLASSIFY), all(), Some(&by_text), "key"),
        (Some(SUMMARY), all(), Some(&filter), "no anchor"),
        (None, all(), Some(&filter), "all rules"),
        (None, JobStates::default(), None, "at least one state"),
        (Some(RuleId(9)), all(), None, "unknown rule"),
    ];
    for (rule, states, filter, expected) in queries {
        let query = JobQuery {
            rule,
            states,
            filter,
            detail: Detail::Summary,
        };
        let error = message(test.job_page(&query, &first_page(100)));
        assert!(error.contains(expected), "{expected}: {error}");
    }
    Ok(())
}

#[test]
fn later_pages_have_the_jobs_of_the_first() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", ""), ("b", ""), ("c", "")])?;
    let query = JobQuery {
        rule: Some(SPLIT),
        states: JobStates::STALE,
        filter: None,
        detail: Detail::Summary,
    };
    let page = test.job_page(&query, &first_page(2))?;
    assert_eq!(page.jobs.len(), 2);
    let run = test.start()?;
    test.split(run)?;
    test.retract(PDF, "c")?;

    let page = test.job_page(
        &query,
        &PageRequest {
            after: page.next_after,
            ..first_page(2)
        },
    )?;
    let [job] = page.jobs.as_slice() else {
        return Err("expected one job".into());
    };
    assert_eq!(test.status_text(job, &page)?, "split c: stale");
    assert!(page.next_after.is_none());
    Ok(())
}

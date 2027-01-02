//! Saved attempts and runs.

use facts_core::{
    AttemptEnding, AttemptPage, AttemptQuery, AttemptsOf, Detail, PageRequest, RunEnding,
};

use super::job_queries::{change_text, first_page, job_text, named, reasons_text};
use super::*;

impl Fixture {
    fn attempt_page(
        &mut self,
        of: AttemptsOf<'_>,
        detail: Detail,
        page: &PageRequest<'_, AttemptId>,
    ) -> Result<AttemptPage, EngineError> {
        let query = AttemptQuery { of, detail };
        self.engine.attempts(self.partition, &query, page)
    }

    /// All attempts, each with why its job had to run and what changed.
    fn attempts(&mut self, of: AttemptsOf<'_>) -> Result<Vec<String>, Box<dyn Error>> {
        let page = self.attempt_page(of, Detail::Full, &first_page(100))?;
        assert!(page.next_after.is_none());
        let schema = self.engine.schema();
        page.attempts
            .iter()
            .map(|attempt| {
                let job = job_text(schema, attempt.job, &page.keys)?;
                let ending = match &attempt.ending {
                    None => "running",
                    Some(AttemptEnding::Accepted) => "accepted",
                    Some(AttemptEnding::Rejected) => "rejected",
                    Some(AttemptEnding::Failed(failure)) => &failure.message,
                    Some(AttemptEnding::Cancelled) => "cancelled",
                    Some(AttemptEnding::Interrupted) => "interrupted",
                };
                let mut text = format!("{job}: {ending} ({})", reasons_text(attempt.reasons));
                for change in &attempt.changes {
                    let change = change_text(schema, attempt.job.rule, change, &page.facts)?;
                    text = format!("{text}; {change}");
                }
                Ok(text)
            })
            .collect()
    }
}

fn of_rule(rule: RuleId) -> AttemptsOf<'static> {
    AttemptsOf::Rule { rule, filter: None }
}

#[test]
fn attempts_tell_why_their_jobs_ran() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "1"), ("b", "1")])?;
    let first = test.start()?;
    test.split(first)?;
    test.end(first)?;

    test.record(PDF, &[("a", "2")])?;
    let second = test.start()?;
    let mut chunk = test.require_claim(second, SPLIT)?;
    for (_, attempt) in named_attempts(&chunk)? {
        chunk.fail(attempt, "broken", "at line 1")?;
    }
    test.finish(&mut chunk)?;
    test.end(second)?;

    let mut changes = ChangeSet::new(test.engine.schema());
    changes.request_rerun(SPLIT, Some(&test.keys(PDF, &["a", "b"])?), "")?;
    test.engine.save(test.partition, &changes, NOW, &NEVER)?;
    test.record(PDF, &[("b", "2")])?;
    let third = test.start()?;
    let mut chunk = test.require_claim(third, SPLIT)?;
    assert_eq!(
        test.attempts(AttemptsOf::Run(third))?,
        [
            "split b: running (inputs, rerun); Pdf b: 1 -> 2",
            "split a: running (not accepted, rerun)",
        ]
    );
    // This is too late to be a reason for the attempts that run.
    test.engine.save(test.partition, &changes, NOW, &NEVER)?;
    for (_, attempt) in named_attempts(&chunk)? {
        chunk.complete(attempt, &test.facts(PAGE, &[])?)?;
    }
    test.finish(&mut chunk)?;
    test.end(third)?;
    test.retract(PDF, "b")?;

    let expected = [
        "split b: accepted (inputs, rerun); Pdf b: 1 -> 2",
        "split a: accepted (not accepted, rerun)",
        "split a: broken (inputs); Pdf a: 1 -> 2",
        "split b: accepted (never ran)",
        "split a: accepted (never ran)",
    ];
    assert_eq!(test.attempts(of_rule(SPLIT))?, expected);
    assert_eq!(test.attempts(AttemptsOf::Run(second))?, expected[2..3]);

    // The facts of `b` are gone, but not its attempts.
    let filter = named("b")?;
    let of = AttemptsOf::Rule {
        rule: SPLIT,
        filter: Some(&filter),
    };
    assert_eq!(test.attempts(of)?, [expected[0], expected[3]]);

    let fourth = test.start()?;
    test.split(fourth)?;
    test.end(fourth)?;
    assert_eq!(
        test.attempts(AttemptsOf::Run(fourth))?,
        ["split a: accepted (rerun)"]
    );
    Ok(())
}

#[test]
fn a_new_version_is_a_reason() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "")])?;
    for version in [1, 2] {
        test.engine = open(sample_schema(version)?, &test.file)?;
        let run = test.start()?;
        let mut chunk = test.require_claim(run, SPLIT)?;
        test.engine.finish_chunk(&mut chunk, true, NOW)?;
        test.end(run)?;
    }
    assert_eq!(
        test.attempts(of_rule(SPLIT))?,
        [
            "split a: cancelled (not accepted)",
            "split a: cancelled (never ran)",
        ]
    );
    let run = test.start()?;
    test.split(run)?;
    test.classify(run, "")?;
    test.engine = open(sample_schema(3)?, &test.file)?;
    let run = test.start()?;
    test.classify(run, "")?;
    let attempts = test.attempts(of_rule(CLASSIFY))?;
    assert_eq!(
        attempts[..2],
        [
            "classify a/2: accepted (version)",
            "classify a/1: accepted (version)",
        ]
    );
    let page = test.attempt_page(of_rule(CLASSIFY), Detail::Summary, &first_page(100))?;
    let versions: Vec<u32> = page
        .attempts
        .iter()
        .map(|attempt| attempt.implementation_version.0)
        .collect();
    assert_eq!(versions, [3, 3, 2, 2]);
    Ok(())
}

#[test]
fn attempts_are_read_in_pages() -> TestResult {
    let mut test = Fixture::new()?;
    for text in ["1", "2", "3"] {
        test.record(PDF, &[("a", text), ("b", text)])?;
        let run = test.start()?;
        test.split(run)?;
        test.end(run)?;
    }
    let filter = named("a")?;
    let runs = test.engine.runs(test.partition, &first_page(100))?.runs;
    let latest = runs.first().ok_or("no run")?.run;
    let queries = [
        (of_rule(SPLIT), 6),
        (AttemptsOf::Run(latest), 2),
        (
            AttemptsOf::Rule {
                rule: SPLIT,
                filter: Some(&filter),
            },
            3,
        ),
    ];
    for (of, expected) in queries {
        let all = test.attempt_page(of, Detail::Full, &first_page(100))?;
        assert_eq!(all.attempts.len(), expected);
        let ids: Vec<AttemptId> = all.attempts.iter().map(|attempt| attempt.attempt).collect();
        let mut newest_first = ids.clone();
        newest_first.sort_unstable_by(|left, right| right.cmp(left));
        assert_eq!(ids, newest_first);

        for max_rows in 1..=4 {
            let mut found = Vec::new();
            let mut request = first_page(max_rows);
            loop {
                let page = test.attempt_page(of, Detail::Full, &request)?;
                assert!(page.attempts.len() <= usize::try_from(max_rows)?);
                found.extend(page.attempts.iter().map(|attempt| attempt.attempt));
                request.after = page.next_after;
                if request.after.is_none() {
                    break;
                }
            }
            assert_eq!(found, ids, "{max_rows}");
        }
    }
    Ok(())
}

#[test]
fn later_pages_leave_out_attempts_made_since_the_first() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "1"), ("b", "1"), ("c", "1")])?;
    let run = test.start()?;
    test.split(run)?;
    test.end(run)?;
    let all = test.attempt_page(of_rule(SPLIT), Detail::Summary, &first_page(100))?;
    let first = test.attempt_page(of_rule(SPLIT), Detail::Summary, &first_page(1))?;

    test.record(PDF, &[("a", "2"), ("b", "2")])?;
    let run = test.start()?;
    test.split(run)?;
    test.end(run)?;
    let request = PageRequest {
        after: first.next_after,
        ..first_page(100)
    };
    let rest = test.attempt_page(of_rule(SPLIT), Detail::Summary, &request)?;
    let ids = |page: &AttemptPage| -> Vec<AttemptId> {
        page.attempts.iter().map(|it| it.attempt).collect()
    };
    assert_eq!([ids(&first), ids(&rest)].concat(), ids(&all));
    Ok(())
}

#[test]
fn a_summary_of_attempts_has_no_details() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "")])?;
    let run = test.start()?;
    let mut chunk = test.require_claim(run, SPLIT)?;
    for (_, attempt) in named_attempts(&chunk)? {
        chunk.fail(attempt, "broken", "at line 1")?;
    }
    test.finish(&mut chunk)?;
    for (detail, details, reasons) in [
        (Detail::Summary, "", ""),
        (Detail::Full, "at line 1", "never ran"),
    ] {
        let page = test.attempt_page(AttemptsOf::Run(run), detail, &first_page(1))?;
        let attempt = page.attempts.first().ok_or("no attempt")?;
        assert_eq!(reasons_text(attempt.reasons), reasons);
        let Some(AttemptEnding::Failed(failure)) = &attempt.ending else {
            return Err("the attempt did not fail".into());
        };
        assert_eq!(failure.message, "broken");
        assert_eq!(failure.details, details);
    }
    Ok(())
}

#[test]
fn an_unknown_ending_of_the_attempt_before_is_damage() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "old")])?;
    let first = test.start()?;
    test.split(first)?;
    test.end(first)?;
    test.record(PDF, &[("a", "new")])?;
    let second = test.start()?;
    test.split(second)?;
    Connection::open(test.file.path_str()?)?.execute(
        "UPDATE facts_attempts SET ending = 9 WHERE run_id = ?1",
        [first.0],
    )?;
    let attempts = test.attempt_page(AttemptsOf::Run(second), Detail::Full, &first_page(1));
    assert!(message(attempts).contains("unknown ending 9"));
    Ok(())
}

#[test]
fn a_rule_without_an_anchor_has_attempts() -> TestResult {
    let mut test = Fixture::new()?;
    let run = test.start()?;
    let mut chunk = test.require_claim(run, SUMMARY)?;
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
    chunk.complete(attempt, &test.facts(REPORT, &[])?)?;
    test.finish(&mut chunk)?;
    let expected = ["summary: accepted (never ran)"];
    assert_eq!(test.attempts(of_rule(SUMMARY))?, expected);

    let other = open_year(&mut test.engine, 2027)?;
    for of in [of_rule(SUMMARY), AttemptsOf::Run(run)] {
        let query = AttemptQuery {
            of,
            detail: Detail::Full,
        };
        let page = test.engine.attempts(other, &query, &first_page(100))?;
        assert_eq!(page.attempts, []);
    }
    assert_eq!(test.attempts(AttemptsOf::Run(RunId(999)))?, [""; 0]);
    let filter = named("a")?;
    let of = AttemptsOf::Rule {
        rule: SUMMARY,
        filter: Some(&filter),
    };
    assert!(message(test.attempt_page(of, Detail::Full, &first_page(1))).contains("no anchor"));
    Ok(())
}

#[test]
fn runs_are_listed_from_the_newest() -> TestResult {
    let mut test = Fixture::new()?;
    let first = test.start()?;
    test.engine.finish_run(first, Timestamp(5))?;
    let other = open_year(&mut test.engine, 2027)?;
    test.engine.start_run(other, NOW)?;
    let second = test.engine.start_run(test.partition, Timestamp(7))?;

    let page = test.engine.runs(test.partition, &first_page(1))?;
    let [run] = page.runs.as_slice() else {
        return Err("expected one run".into());
    };
    assert_eq!(
        (run.run, run.started_at, run.ended_at, run.ending),
        (second, Timestamp(7), None, None)
    );
    let page = test.engine.runs(
        test.partition,
        &PageRequest {
            after: page.next_after,
            ..first_page(1)
        },
    )?;
    let [run] = page.runs.as_slice() else {
        return Err("expected one run".into());
    };
    assert_eq!(
        (run.run, run.started_at, run.ended_at, run.ending),
        (first, NOW, Some(Timestamp(5)), Some(RunEnding::Finished))
    );
    assert!(page.next_after.is_none());
    Ok(())
}

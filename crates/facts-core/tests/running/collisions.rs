//! Several jobs that output the same fact.

use facts_core::{Filter, Fingerprint};

use super::*;

#[derive(Debug, PartialEq, Eq)]
struct Report {
    name: String,
    /// The job of each candidate and the text that it says, first that of the holder.
    candidates: Vec<(String, String)>,
    differs: bool,
    has_manual_entry: bool,
}

fn report(name: &str, candidates: &[(&str, &str)], differs: bool) -> Report {
    Report {
        name: name.to_owned(),
        candidates: candidates
            .iter()
            .map(|(job, text)| ((*job).to_owned(), (*text).to_owned()))
            .collect(),
        differs,
        has_manual_entry: false,
    }
}

impl Fixture {
    fn collisions(
        &mut self,
        kind: KindId,
        filter: Option<&Filter>,
    ) -> Result<Vec<Report>, Box<dyn Error>> {
        let mut reports = Vec::new();
        let mut after = None;
        loop {
            let page = self
                .engine
                .collisions(self.partition, kind, filter, after, 1, &NEVER)?;
            for (row, collision) in page.collisions.iter().enumerate() {
                let mut candidates = Vec::new();
                for index in collision.candidates.clone() {
                    let candidate = page.candidates.get(index).ok_or("no candidate")?;
                    let rule = self.engine.schema().rule(candidate.rule).ok_or("no rule")?;
                    let mut job = rule.name.clone();
                    if let Some(key) = candidate.job_key {
                        let (_, keys) = page.job_keys.get(key.batch).ok_or("no keys")?;
                        job = format!("{job} {}", text(keys, key.row, NAME)?);
                    }
                    candidates.push((job, text(&page.facts, index, TEXT)?));
                }
                reports.push(Report {
                    name: text(&page.keys, row, NAME)?,
                    candidates,
                    differs: collision.differs,
                    has_manual_entry: collision.has_manual_entry,
                });
            }
            after = page.next_after;
            if after.is_none() {
                return Ok(reports);
            }
        }
    }

    fn shared_text(&mut self) -> Result<Option<String>, Box<dyn Error>> {
        let pages = self.current(PAGE)?;
        let shared = pages.into_iter().find(|(name, _)| name == "shared");
        Ok(shared.map(|(_, text)| text))
    }

    /// Splits the PDF `b` and then `a`, which both have the page `shared`.
    fn with_collision() -> Result<(Self, RunId), Box<dyn Error>> {
        let mut test = Self::new()?;
        test.record(PDF, &[("b", "")])?;
        let run = test.start()?;
        test.split_into(run, &[("shared", "from b"), ("own", "")])?;
        test.record(PDF, &[("a", "")])?;
        test.split_into(run, &[("shared", "from a")])?;
        Ok((test, run))
    }
}

#[test]
fn the_job_that_joined_first_holds_a_fact() -> TestResult {
    let (mut test, run) = Fixture::with_collision()?;
    let [a, b] = [("split a", "from a"), ("split b", "from b")];
    assert_eq!(test.names(PAGE)?, ["shared", "own"]);
    assert_eq!(
        test.collisions(PAGE, None)?,
        [report("shared", &[b, a], true)]
    );
    assert_eq!(test.shared_text()?.as_deref(), Some("from b"));

    test.retract(PDF, "b")?;
    assert_eq!(test.shared_text()?.as_deref(), Some("from a"));
    assert_eq!(test.names(PAGE)?, ["shared"]);
    assert_eq!(test.collisions(PAGE, None)?, []);

    // It returns behind the other.
    test.record(PDF, &[("b", "")])?;
    assert_eq!(test.shared_text()?.as_deref(), Some("from a"));
    assert_eq!(
        test.collisions(PAGE, None)?,
        [report("shared", &[a, b], true)]
    );
    assert!(test.claim(run, SPLIT)?.is_none());
    Ok(())
}

#[test]
fn a_job_that_runs_again_keeps_its_place_unless_it_left() -> TestResult {
    let (mut test, run) = Fixture::with_collision()?;
    test.record(PDF, &[("b", "new")])?;
    test.split_into(run, &[("shared", "newer")])?;
    assert_eq!(test.shared_text()?.as_deref(), Some("newer"));

    test.record(PDF, &[("b", "newer")])?;
    test.split_into(run, &[("own", "")])?;
    assert_eq!(test.shared_text()?.as_deref(), Some("from a"));
    test.record(PDF, &[("b", "newest")])?;
    test.split_into(run, &[("shared", "returned")])?;
    assert_eq!(test.shared_text()?.as_deref(), Some("from a"));
    Ok(())
}

#[test]
fn the_rule_and_then_the_key_decide_between_equal_places() -> TestResult {
    let mut test = Fixture::with_schema(schema_with_shared_kinds(1)?)?;
    test.record(PDF, &[("c", ""), ("b", "")])?;
    let run = test.start()?;
    test.split_each(run, &[("b", &[("x", "b")]), ("c", &[("x", "c")])])?;
    let [b, c] = [("split b", "b"), ("split c", "c")];
    assert_eq!(test.collisions(PAGE, None)?, [report("x", &[b, c], true)]);

    test.retract(PDF, "c")?;
    for rule in [OUTLINE, CLASSIFY] {
        let mut chunk = test.require_claim(run, rule)?;
        for (_, attempt) in named_attempts(&chunk)? {
            chunk.complete(attempt, &test.facts(CLASS, &[("x", "same")])?)?;
        }
        test.finish(&mut chunk)?;
    }
    let [classify, outline] = [("classify x", "same"), ("outline b", "same")];
    let expected = [report("x", &[outline, classify], false)];
    assert_eq!(test.collisions(CLASS, None)?, expected);

    // When the PDF returns, both take its place, and `classify` is declared first.
    test.retract(PDF, "b")?;
    test.record(PDF, &[("b", "")])?;
    let expected = [report("x", &[classify, outline], false)];
    assert_eq!(test.collisions(CLASS, None)?, expected);
    Ok(())
}

#[test]
fn a_manual_entry_ranks_above_all_candidates() -> TestResult {
    let (mut test, run) = Fixture::with_collision()?;
    test.enter(PAGE, "shared", "typed")?;
    assert_eq!(test.shared_text()?.as_deref(), Some("typed"));
    let expected = Report {
        has_manual_entry: true,
        ..report(
            "shared",
            &[("split b", "from b"), ("split a", "from a")],
            true,
        )
    };
    assert_eq!(test.collisions(PAGE, None)?, [expected]);

    // One candidate with an entry is no collision.
    test.enter(PAGE, "own", "typed")?;
    assert_eq!(test.collisions(PAGE, None)?.len(), 1);

    // The classes of the page keep their place.
    test.classify(run, "")?;
    test.withdraw(PAGE, "shared")?;
    assert_eq!(test.names(CLASS)?, ["shared", "own"]);
    Ok(())
}

#[test]
fn a_collision_makes_nothing_run_again() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "")])?;
    let run = test.start()?;
    test.split_into(run, &[("shared", "from a")])?;
    test.classify(run, "")?;
    test.record(PDF, &[("b", "")])?;
    test.split_into(run, &[("shared", "from b")])?;
    assert!(test.claim(run, CLASSIFY)?.is_none());

    // Now the other one counts.
    test.retract(PDF, "a")?;
    assert_eq!(test.frontier(run, CLASSIFY)?.counts().to_run, 1);
    Ok(())
}

#[test]
fn only_the_job_of_the_holder_blocks_others() -> TestResult {
    let (mut test, run) = Fixture::with_collision()?;
    test.record(PDF, &[("a", "new")])?;
    assert_eq!(test.frontier(run, CLASSIFY)?.counts().blocked, 0);
    test.record(PDF, &[("b", "new")])?;
    let counts = test.frontier(run, CLASSIFY)?.counts();
    assert_eq!((counts.blocked, counts.to_run), (2, 0));
    test.enter(PAGE, "shared", "typed")?;
    let counts = test.frontier(run, CLASSIFY)?.counts();
    assert_eq!((counts.blocked, counts.to_run), (1, 1));
    Ok(())
}

#[test]
fn collisions_are_filtered_by_key() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", ""), ("b", "")])?;
    let run = test.start()?;
    let pages: &[_] = &[("x", ""), ("y", "")];
    test.split_each(run, &[("a", pages), ("b", pages)])?;
    let equals = |property, text| Filter::Equals(property, Fingerprint::of(Value::Text(text)));
    let found = test.collisions(PAGE, Some(&equals(NAME, "y")))?;
    let names: Vec<_> = found.iter().map(|report| report.name.as_str()).collect();
    assert_eq!(names, ["y"]);
    assert_eq!(test.collisions(PAGE, None)?.len(), 2);
    assert_eq!(test.collisions(PDF, None)?, []);

    let error = test.engine.collisions(
        test.partition,
        PAGE,
        Some(&equals(TEXT, "")),
        None,
        1,
        &NEVER,
    );
    assert!(message(error).contains("can only use the key"));
    Ok(())
}

//! Facts that the user enters by hand, and rerun requests.

use facts_core::{ChangeCounts, Filter, Fingerprint};

use super::*;

/// The name of an entry with its text, or `None` if it is a retraction, and its note.
type Entry = (String, Option<String>, String);
/// The name of an entry with what the jobs output then and now.
type Outdated = (String, Option<String>, Option<String>);

impl Fixture {
    fn save(
        &mut self,
        add: impl FnOnce(&Self, &mut ChangeSet) -> TestResult,
    ) -> Result<ChangeCounts, Box<dyn Error>> {
        let mut changes = ChangeSet::new(self.engine.schema());
        add(self, &mut changes)?;
        Ok(self.engine.save(self.partition, &changes, NOW, &NEVER)?)
    }

    pub(crate) fn enter(
        &mut self,
        kind: KindId,
        name: &str,
        text: &str,
    ) -> Result<ChangeCounts, Box<dyn Error>> {
        self.save(|test, changes| {
            Ok(changes.add_manual_entries(&test.facts(kind, &[(name, text)])?, "by hand")?)
        })
    }

    pub(crate) fn withdraw(
        &mut self,
        kind: KindId,
        name: &str,
    ) -> Result<ChangeCounts, Box<dyn Error>> {
        self.save(|test, changes| Ok(changes.withdraw_manual_entries(&test.keys(kind, &[name])?)?))
    }

    fn request(&mut self, rule: RuleId, anchor: (KindId, &str)) -> TestResult {
        let counts = self.save(|test, changes| {
            let keys = test.keys(anchor.0, &[anchor.1])?;
            Ok(changes.request_rerun(rule, Some(&keys), "again")?)
        })?;
        assert_eq!(counts.rerun_requests, 1);
        Ok(())
    }

    /// Reads all entries in pages of one.
    fn entries(
        &mut self,
        kind: KindId,
        filter: Option<&Filter>,
    ) -> Result<Vec<Entry>, Box<dyn Error>> {
        let mut entries = Vec::new();
        let mut after = None;
        loop {
            let page =
                self.engine
                    .manual_entries(self.partition, kind, filter, after, 1, &NEVER)?;
            for (row, entry) in page.entries.iter().enumerate() {
                let content = (!entry.is_retraction)
                    .then(|| text(&page.facts, row, TEXT))
                    .transpose()?;
                let name = text(&page.facts, row, NAME)?;
                entries.push((name, content, entry.note.clone()));
            }
            after = page.next_after;
            if after.is_none() {
                return Ok(entries);
            }
        }
    }

    fn outdated(&mut self, kind: KindId) -> Result<Vec<Outdated>, Box<dyn Error>> {
        let mut entries = Vec::new();
        let mut after = None;
        loop {
            let page = self.engine.outdated_manual_entries(
                self.partition,
                kind,
                None,
                after,
                1,
                &NEVER,
            )?;
            let jobs_text =
                |row: Option<usize>| row.map(|row| text(&page.jobs_facts, row, TEXT)).transpose();
            for (row, entry) in page.entries.iter().enumerate() {
                let name = text(&page.facts, row, NAME)?;
                entries.push((name, jobs_text(entry.then)?, jobs_text(entry.now)?));
            }
            after = page.next_after;
            if after.is_none() {
                return Ok(entries);
            }
        }
    }

    /// Records the PDF `a` and runs `split` and `classify`.
    fn with_classes() -> Result<(Self, RunId), Box<dyn Error>> {
        let mut test = Self::new()?;
        test.record(PDF, &[("a", "")])?;
        let run = test.start()?;
        test.split(run)?;
        test.classify(run, "Iom")?;
        Ok((test, run))
    }
}

fn entered(manual_entries: u32) -> ChangeCounts {
    ChangeCounts {
        manual_entries,
        ..ChangeCounts::default()
    }
}

fn withdrawn(withdrawn_entries: u32) -> ChangeCounts {
    ChangeCounts {
        withdrawn_entries,
        ..ChangeCounts::default()
    }
}

const UNCHANGED: ChangeCounts = ChangeCounts {
    added: 0,
    changed: 0,
    retracted: 0,
    unchanged: 1,
    manual_entries: 0,
    withdrawn_entries: 0,
    rerun_requests: 0,
};

fn owned(facts: &[(&str, &str)]) -> Vec<(String, String)> {
    facts
        .iter()
        .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
        .collect()
}

fn outdated(name: &str, then: Option<&str>, now: Option<&str>) -> Outdated {
    let [then, now] = [then, now].map(|text| text.map(str::to_owned));
    (name.to_owned(), then, now)
}

#[test]
fn an_entry_counts_until_it_is_withdrawn() -> TestResult {
    let (mut test, run) = Fixture::with_classes()?;
    assert_eq!(test.enter(CLASS, "a/1", "Ion")?, entered(1));
    assert_eq!(
        test.current(CLASS)?,
        owned(&[("a/1", "Ion"), ("a/2", "Iom")])
    );
    assert_eq!(test.names(CLASS)?, ["a/1", "a/2"]);

    // The job goes on, and does not touch the entry.
    test.request(CLASSIFY, (PAGE, "a/1"))?;
    test.classify(run, "Iov")?;
    assert_eq!(
        test.current(CLASS)?,
        owned(&[("a/1", "Ion"), ("a/2", "Iom")])
    );

    assert_eq!(test.withdraw(CLASS, "a/1")?, withdrawn(1));
    assert_eq!(
        test.current(CLASS)?,
        owned(&[("a/1", "Iov"), ("a/2", "Iom")])
    );
    assert_eq!(test.withdraw(CLASS, "a/1")?, UNCHANGED);
    assert_eq!(test.withdraw(CLASS, "unknown")?, UNCHANGED);
    assert_eq!(test.entries(CLASS, None)?, []);
    Ok(())
}

#[test]
fn an_entry_can_be_withdrawn_although_an_old_output_is_damaged() -> TestResult {
    let (mut test, run) = Fixture::with_classes()?;
    test.enter(CLASS, "a/1", "Ion")?;
    test.request(CLASSIFY, (PAGE, "a/1"))?;
    test.classify(run, "Iov")?;
    let damaged = Connection::open(test.file.path_str()?)?.execute(
        "UPDATE facts_k2_versions SET p1 = 'damaged' WHERE is_current = 0",
        [],
    )?;
    assert_eq!(damaged, 1);
    let outdated =
        test.engine
            .outdated_manual_entries(test.partition, CLASS, None, None, 10, &NEVER);
    assert!(matches!(
        outdated,
        Err(EngineError::Database(DatabaseError::Damaged { .. }))
    ));

    assert_eq!(test.withdraw(CLASS, "a/1")?, withdrawn(1));
    assert_eq!(
        test.current(CLASS)?,
        owned(&[("a/1", "Iov"), ("a/2", "Iom")])
    );
    Ok(())
}

#[test]
fn an_entry_needs_no_job_and_others_can_read_it() -> TestResult {
    let mut test = Fixture::new()?;
    test.enter(PAGE, "typed", "")?;
    assert_eq!(test.names(PAGE)?, ["typed"]);
    let run = test.start()?;
    test.classify(run, "Ion")?;
    assert_eq!(test.names(CLASS)?, ["typed"]);

    test.withdraw(PAGE, "typed")?;
    assert_eq!(test.names(PAGE)?, [""; 0]);
    assert_eq!(test.names(CLASS)?, [""; 0]);
    test.enter(PAGE, "typed", "")?;
    assert_eq!(test.names(CLASS)?, ["typed"]);
    Ok(())
}

#[test]
fn an_entry_stays_when_its_sources_are_gone() -> TestResult {
    let (mut test, run) = Fixture::with_classes()?;
    test.enter(PAGE, "a/1", "typed")?;
    test.retract(PDF, "a")?;
    assert_eq!(test.names(PAGE)?, ["a/1"]);
    assert_eq!(test.names(CLASS)?, ["a/1"]);
    assert_eq!(test.frontier(run, CLASSIFY)?.counts().to_run, 1);
    test.withdraw(PAGE, "a/1")?;
    assert_eq!(test.names(CLASS)?, [""; 0]);
    Ok(())
}

#[test]
fn a_retraction_by_hand_hides_a_fact_and_what_is_made_from_it() -> TestResult {
    let (mut test, run) = Fixture::with_classes()?;
    let retract = |test: &Fixture, changes: &mut ChangeSet| -> TestResult {
        Ok(changes.retract(&test.keys(PAGE, &["a/1", "junk"])?, "junk")?)
    };
    assert_eq!(test.save(retract)?, entered(2));
    assert_eq!(test.names(PAGE)?, ["a/2"]);
    assert_eq!(test.names(CLASS)?, ["a/2"]);
    assert_eq!(test.frontier(run, CLASSIFY)?.counts().up_to_date, 1);
    // The keys are still readable.
    let retraction = |name: &str| (name.to_owned(), None, "junk".to_owned());
    assert_eq!(
        test.entries(PAGE, None)?,
        [retraction("a/1"), retraction("junk")]
    );

    let same = ChangeCounts {
        unchanged: 2,
        ..ChangeCounts::default()
    };
    assert_eq!(test.save(retract)?, same);
    test.withdraw(PAGE, "a/1")?;
    test.withdraw(PAGE, "junk")?;
    assert_eq!(test.names(PAGE)?, ["a/1", "a/2"]);
    assert_eq!(test.names(CLASS)?, ["a/1", "a/2"]);
    Ok(())
}

#[test]
fn an_entry_is_outdated_once_the_jobs_output_something_else() -> TestResult {
    let (mut test, run) = Fixture::with_classes()?;
    test.enter(CLASS, "a/1", "Ion")?;
    assert_eq!(test.enter(CLASS, "a/1", "Ion")?, UNCHANGED);
    assert_eq!(test.outdated(CLASS)?, []);

    // The same result again is no change.
    test.request(CLASSIFY, (PAGE, "a/1"))?;
    test.classify(run, "Iom")?;
    assert_eq!(test.outdated(CLASS)?, []);

    test.request(CLASSIFY, (PAGE, "a/1"))?;
    test.classify(run, "Iov")?;
    let changed = outdated("a/1", Some("Iom"), Some("Iov"));
    assert_eq!(test.outdated(CLASS)?, [changed]);

    // Entering it again says that it is still right.
    assert_eq!(test.enter(CLASS, "a/1", "Ion")?, entered(1));
    assert_eq!(test.outdated(CLASS)?, []);

    // The job agrees.
    test.request(CLASSIFY, (PAGE, "a/1"))?;
    test.classify(run, "Ion")?;
    assert_eq!(test.outdated(CLASS)?, []);
    Ok(())
}

#[test]
fn an_entry_is_outdated_when_jobs_start_or_stop_to_output_the_fact() -> TestResult {
    let mut test = Fixture::new()?;
    test.enter(PAGE, "a/1", "typed")?;
    test.enter(PAGE, "typed", "")?;
    assert_eq!(test.outdated(PAGE)?, []);
    test.record(PDF, &[("a", "")])?;
    let run = test.start()?;
    test.split(run)?;
    assert_eq!(test.outdated(PAGE)?, [outdated("a/1", None, Some("one"))]);

    test.enter(PAGE, "a/1", "typed")?;
    test.enter(PAGE, "a/2", "typed")?;
    assert_eq!(test.outdated(PAGE)?, []);
    test.retract(PDF, "a")?;
    let gone = [
        outdated("a/1", Some("one"), None),
        outdated("a/2", Some("two"), None),
    ];
    assert_eq!(test.outdated(PAGE)?, gone);

    // A retraction agrees with jobs that no longer output the fact.
    test.record(PDF, &[("a", "")])?;
    test.save(|test, changes| Ok(changes.retract(&test.keys(PAGE, &["a/1", "a/2"])?, "")?))?;
    test.retract(PDF, "a")?;
    assert_eq!(test.outdated(PAGE)?, []);
    Ok(())
}

#[test]
fn an_entry_remembers_what_the_jobs_output_after_the_rest_of_its_change_set() -> TestResult {
    let (mut test, _) = Fixture::with_classes()?;
    test.save(|test, changes| {
        changes.add_manual_entries(&test.facts(CLASS, &[("a/1", "Ion")])?, "")?;
        Ok(changes.retract(&test.keys(PAGE, &["a/1"])?, "")?)
    })?;
    assert_eq!(test.outdated(CLASS)?, []);
    test.withdraw(PAGE, "a/1")?;
    assert_eq!(test.outdated(CLASS)?, [outdated("a/1", None, Some("Iom"))]);
    Ok(())
}

#[test]
fn the_last_change_of_an_entry_in_a_set_counts() -> TestResult {
    let mut test = Fixture::new()?;
    let counts = test.save(|test, changes| {
        changes.add_manual_entries(&test.facts(PAGE, &[("a", "1"), ("b", "1")])?, "")?;
        changes.withdraw_manual_entries(&test.keys(PAGE, &["a"])?)?;
        Ok(changes.add_manual_entries(&test.facts(PAGE, &[("b", "2")])?, "")?)
    })?;
    let expected = ChangeCounts {
        manual_entries: 1,
        unchanged: 1,
        ..ChangeCounts::default()
    };
    assert_eq!(counts, expected);
    assert_eq!(test.current(PAGE)?, owned(&[("b", "2")]));
    Ok(())
}

#[test]
fn entries_can_be_filtered() -> TestResult {
    let mut test = Fixture::new()?;
    for (name, text) in [("a", "1"), ("b", "2"), ("c", "1")] {
        test.enter(PAGE, name, text)?;
    }
    test.save(|test, changes| Ok(changes.retract(&test.keys(PAGE, &["d"])?, "")?))?;
    let equals = |property, text| Filter::Equals(property, Fingerprint::of(Value::Text(text)));
    let either = |left, right| Filter::Or(Box::new(left), Box::new(right));
    for (filter, expected) in [
        (equals(TEXT, "1"), vec!["a", "c"]),
        (equals(NAME, "b"), vec!["b"]),
        (equals(NAME, "d"), vec!["d"]),
        (either(equals(NAME, "b"), equals(NAME, "d")), vec!["b", "d"]),
        (either(equals(TEXT, "1"), equals(NAME, "d")), vec!["a", "c"]),
    ] {
        let entries = test.entries(PAGE, Some(&filter))?;
        let names: Vec<_> = entries.iter().map(|(name, ..)| name.as_str()).collect();
        assert_eq!(names, expected);
    }
    // The host records these.
    test.record(PDF, &[("a", "")])?;
    assert_eq!(test.entries(PDF, None)?, []);
    assert_eq!(test.outdated(PDF)?, []);
    Ok(())
}

#[test]
fn only_derived_facts_have_entries() -> TestResult {
    let test = Fixture::new()?;
    let mut changes = ChangeSet::new(test.engine.schema());
    for result in [
        changes.add_manual_entries(&test.facts(PDF, &[("a", "")])?, ""),
        changes.withdraw_manual_entries(&test.keys(PDF, &["a"])?),
    ] {
        assert!(message(result).contains("no rule outputs it"));
    }
    Ok(())
}

#[test]
fn an_entry_with_a_file_is_refused() -> TestResult {
    let mut schema = Schema::default();
    let kind = schema.add_kind("image")?;
    schema.add_property(
        kind,
        prop("name", PropertyType::Text, Keep::Value, PropertyRole::Key),
    )?;
    let file = schema.add_property(
        kind,
        prop(
            "file",
            PropertyType::File,
            Keep::Value,
            PropertyRole::Optional,
        ),
    )?;
    let rule = schema.add_rule("draw", 1)?;
    schema.add_output(rule, kind, Cardinality::Many)?;
    let schema = Arc::new(schema);
    let mut facts = FactBatch::new(&schema);
    facts.add(RowKind::Kind(kind))?;
    facts.set(NAME, Value::Text("a"))?;
    let mut changes = ChangeSet::new(&schema);
    changes.add_manual_entries(&facts, "")?;
    facts.set(
        file,
        Value::File {
            folder: None,
            path: "a.png",
            meta: FileMeta {
                size: 0,
                modified_at: NOW,
                hash: Hash::of_bytes(b""),
            },
        },
    )?;
    assert!(message(changes.add_manual_entries(&facts, "")).contains("file"));
    Ok(())
}

#[test]
fn a_requested_job_is_stale_until_a_later_attempt_is_accepted() -> TestResult {
    let (mut test, run) = Fixture::with_classes()?;
    test.request(CLASSIFY, (PAGE, "a/1"))?;
    let mut running = test.require_claim(run, CLASSIFY)?;
    assert_eq!(running.jobs().len(), 1);

    // The attempt that runs already does not answer another request.
    test.request(CLASSIFY, (PAGE, "a/1"))?;
    for (name, attempt) in named_attempts(&running)? {
        running.complete(attempt, &test.facts(CLASS, &[(&name, "Iom")])?)?;
    }
    assert_eq!(test.finish(&mut running)?, accepted(1));
    assert_eq!(test.frontier(run, CLASSIFY)?.counts().to_run, 1);
    test.classify(run, "Iom")?;
    let counts = test.frontier(run, CLASSIFY)?.counts();
    assert_eq!((counts.to_run, counts.up_to_date), (0, 2));
    Ok(())
}

#[test]
fn a_request_lets_a_failed_job_run_again() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "")])?;
    let run = test.start()?;
    let fail = |test: &mut Fixture| -> TestResult {
        let mut chunk = test.require_claim(run, SPLIT)?;
        assert_eq!(test.finish(&mut chunk)?.failed, 1);
        Ok(())
    };
    fail(&mut test)?;
    assert!(test.claim(run, SPLIT)?.is_none());
    test.request(SPLIT, (PDF, "a"))?;
    fail(&mut test)?;
    // The request is not answered, but the job is still tried only once.
    assert!(test.claim(run, SPLIT)?.is_none());
    test.end(run)?;
    let run = test.start()?;
    test.split(run)?;
    assert!(test.claim(run, SPLIT)?.is_none());
    Ok(())
}

#[test]
fn a_job_that_is_named_twice_is_requested_once() -> TestResult {
    let (mut test, run) = Fixture::with_classes()?;
    let counts = test.save(|test, changes| {
        let pages = test.keys(PAGE, &["a/1", "a/1", "a/2", "a/1"])?;
        Ok(changes.request_rerun(CLASSIFY, Some(&pages), "")?)
    })?;
    assert_eq!(counts.rerun_requests, 2);
    assert_eq!(test.frontier(run, CLASSIFY)?.counts().to_run, 2);
    Ok(())
}

#[test]
fn a_requested_job_must_exist_after_the_other_changes() -> TestResult {
    let mut test = Fixture::new()?;
    let counts = test.save(|test, changes| {
        changes.request_rerun(SPLIT, Some(&test.keys(PDF, &["a"])?), "")?;
        changes.request_rerun(SUMMARY, None, "")?;
        Ok(changes.record(&test.facts(PDF, &[("a", "")])?, "")?)
    })?;
    assert_eq!((counts.added, counts.rerun_requests), (1, 2));

    // The set also records a fact, which must not be saved.
    let mut save = |retracted: &str, requested: &str| -> Result<_, Box<dyn Error>> {
        let mut changes = ChangeSet::new(test.engine.schema());
        changes.record(&test.facts(PDF, &[("b", "")])?, "")?;
        changes.retract(&test.keys(PDF, &[retracted])?, "")?;
        changes.request_rerun(SPLIT, Some(&test.keys(PDF, &[requested])?), "")?;
        let saved = test.engine.save(test.partition, &changes, NOW, &NEVER);
        assert_eq!(test.names(PDF)?, ["a"]);
        Ok(saved)
    };
    for (retracted, requested) in [("a", "a"), ("unknown", "unknown")] {
        let saved = save(retracted, requested)?;
        assert!(matches!(saved, Err(EngineError::JobNotFound(SPLIT))));
    }
    Ok(())
}

#[test]
fn a_request_must_name_jobs_of_its_rule() -> TestResult {
    let test = Fixture::new()?;
    let mut changes = ChangeSet::new(test.engine.schema());
    let pages = test.keys(PAGE, &["a"])?;
    for (result, expected) in [
        (
            changes.request_rerun(SPLIT, Some(&pages), ""),
            "no jobs for facts of kind 'page'",
        ),
        (changes.request_rerun(SPLIT, None, ""), "has an anchor"),
        (
            changes.request_rerun(SUMMARY, Some(&pages), ""),
            "has no anchor",
        ),
        (
            changes.request_rerun(RuleId(99), None, ""),
            "unknown rule id",
        ),
    ] {
        assert!(message(result).contains(expected));
    }
    Ok(())
}

//! What a fact was made from.

use facts_core::{Lineage, MatchBlocks};

use super::job_queries::{job_text, text_at};
use super::lookups::{GRADE, PACKAGE, Row, STUDENT, SUBMISSION, row};
use super::sets::{GATHER, of_submissions};
use super::*;

impl Fixture {
    fn lineage(&mut self, kind: KindId, name: &str) -> Result<Option<Lineage>, Box<dyn Error>> {
        let key = self.keys(kind, &[name])?;
        Ok(self.engine.lineage(self.partition, &key, &NEVER)?)
    }

    fn request_gather(&mut self) -> TestResult {
        let mut changes = ChangeSet::new(self.engine.schema());
        changes.request_rerun(GATHER, Some(&self.keys(STUDENT, &["ion"])?), "")?;
        self.engine.save(self.partition, &changes, NOW, &NEVER)?;
        Ok(())
    }

    /// The facts with what output each, and then what each job read.
    fn lineage_text(&mut self, kind: KindId, name: &str) -> Result<Vec<String>, Box<dyn Error>> {
        let lineage = self.lineage(kind, name)?.ok_or("no such fact")?;
        let schema = self.engine.schema();
        let fact_text = |index: usize| -> Result<String, Box<dyn Error>> {
            let fact = lineage.facts.get(index).ok_or("no such fact")?;
            let (kind, _) = lineage.values.get(fact.row.batch).ok_or("no batch")?;
            let kind = &schema.kind(*kind).ok_or("no kind")?.name;
            let text = text_at(&lineage.values, fact.row, TEXT)?;
            Ok(format!(
                "{kind} {}={text}",
                text_at(&lineage.values, fact.row, NAME)?
            ))
        };
        let mut lines = Vec::new();
        for (index, fact) in lineage.facts.iter().enumerate() {
            let source = match fact.job {
                Some(job) => {
                    let job = lineage.jobs.get(job).ok_or("no such job")?;
                    job_text(schema, job.job, &lineage.keys)?
                }
                None if fact.is_manual => "the user".to_owned(),
                None => "the host".to_owned(),
            };
            lines.push(format!("{} from {source}", fact_text(index)?));
        }
        for job in &lineage.jobs {
            let rule = schema.rule(job.job.rule).ok_or("no rule")?;
            let mut text = job_text(schema, job.job, &lineage.keys)?;
            for read in &job.reads {
                let input = &rule.input(read.input).ok_or("no input")?.name;
                let facts = read.facts.iter().map(|fact| fact_text(*fact));
                let facts = facts.collect::<Result<Vec<_>, _>>()?;
                text = format!("{text}; {input}: [{}]", facts.join(", "));
            }
            lines.push(text);
        }
        Ok(lines)
    }
}

#[test]
fn a_lineage_goes_back_to_what_the_host_recorded() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "old"), ("b", "")])?;
    let run = test.start()?;
    test.split(run)?;
    test.classify(run, "title")?;
    test.end(run)?;
    let expected = |text: &str| {
        [
            "class a/1=title from classify a/1".to_owned(),
            "page a/1=one from split a".to_owned(),
            format!("pdf a={text} from the host"),
            format!("split a; Pdf: [pdf a={text}]"),
            "classify a/1; Page: [page a/1=one]".to_owned(),
        ]
    };
    assert_eq!(test.lineage_text(CLASS, "a/1")?, expected("old"));
    assert_eq!(test.lineage_text(PDF, "b")?, ["pdf b= from the host"]);

    // It stays as it was, until the jobs run again.
    test.record(PDF, &[("a", "new")])?;
    assert_eq!(test.lineage_text(CLASS, "a/1")?, expected("old"));

    test.retract(PDF, "b")?;
    for (kind, name) in [(PDF, "b"), (CLASS, "b/1"), (CLASS, "x")] {
        assert!(test.lineage(kind, name)?.is_none());
    }
    Ok(())
}

#[test]
fn a_manual_entry_has_no_job() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "")])?;
    let run = test.start()?;
    test.split(run)?;
    let mut changes = ChangeSet::new(test.engine.schema());
    changes.add_manual_entries(&test.facts(PAGE, &[("a/1", "mine")])?, "")?;
    test.engine.save(test.partition, &changes, NOW, &NEVER)?;
    test.classify(run, "title")?;
    assert_eq!(
        test.lineage_text(CLASS, "a/1")?,
        [
            "class a/1=title from classify a/1",
            "page a/1=mine from the user",
            "classify a/1; Page: [page a/1=mine]",
        ]
    );
    Ok(())
}

#[test]
fn what_several_jobs_read_is_there_once() -> TestResult {
    let mut test = Fixture::with_match(of_submissions(MatchBlocks::Never))?;
    test.record_rows(STUDENT, &[row("ion", "")])?;
    test.record_rows(SUBMISSION, &[row("1", "ion"), row("2", "ion")])?;
    test.record_rows(GRADE, &[row("g", "1"), row("h", "1")])?;
    let run = test.start()?;
    test.gather(run)?;
    let key = test.keys(PACKAGE, &["ion"])?;
    let lineage = test.engine.lineage(test.partition, &key, &NEVER)?;
    let lineage = lineage.ok_or("no such fact")?;
    assert_eq!(lineage.facts.len(), 6);
    let [job] = lineage.jobs.as_slice() else {
        return Err("expected one job".into());
    };
    let counts: Vec<usize> = job.reads.iter().map(|read| read.facts.len()).collect();
    assert_eq!(counts, [1, 2, 2]);

    test.retract(SUBMISSION, "1")?;
    test.retract(SUBMISSION, "2")?;
    let mut counts = Vec::new();
    for note in ["", "new"] {
        let mut chunk = test.require_claim(run, GATHER)?;
        let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
        let package = Row {
            note,
            ..row("ion", "")
        };
        chunk.complete(attempt, &test.rows(PACKAGE, &[package])?)?;
        test.finish(&mut chunk)?;
        let lineage = test.engine.lineage(test.partition, &key, &NEVER)?;
        let lineage = lineage.ok_or("no such fact")?;
        let reads = lineage.jobs.iter().flat_map(|job| &job.reads);
        counts.push(reads.map(|read| read.facts.len()).collect::<Vec<_>>());
        test.request_gather()?;
    }
    // The second attempt had the same result as the first, so the third is the first that replaces it.
    assert_eq!(counts, [[1, 2, 2], [1, 0, 0]]);
    Ok(())
}

#[test]
fn a_job_is_there_for_each_attempt_whose_facts_were_used() -> TestResult {
    let mut schema = sample_schema(1)?;
    let collect = schema.add_rule("collect", ImplementationVersion(1))?;
    schema.add_output(collect, REPORT, Cardinality::One)?;
    schema.add_anchor(collect, "Pdf", PDF)?;
    schema.add_lookup_set(collect, "Pages", PAGE)?;
    let mut test = Fixture::with_schema(schema)?;
    for pdf in ["old", "new"] {
        test.record(PDF, &[("a", pdf)])?;
        let run = test.start()?;
        // Only the first page is another one the second time.
        test.split_into(run, &[("a/1", pdf), ("a/2", "same")])?;
        let mut chunk = test.require_claim(run, collect)?;
        for (name, attempt) in named_attempts(&chunk)? {
            chunk.complete(attempt, &test.facts(REPORT, &[(&name, pdf)])?)?;
        }
        test.finish(&mut chunk)?;
        test.end(run)?;
    }
    assert_eq!(
        test.lineage_text(REPORT, "a")?,
        [
            "report a=new from collect a",
            "pdf a=new from the host",
            "page a/1=new from split a",
            "page a/2=same from split a",
            "pdf a=old from the host",
            "split a; Pdf: [pdf a=old]",
            "split a; Pdf: [pdf a=new]",
            "collect a; Pdf: [pdf a=new]; Pages: [page a/1=new, page a/2=same]",
        ]
    );
    Ok(())
}

#[test]
fn a_lineage_needs_one_key() -> TestResult {
    let mut test = Fixture::new()?;
    for (names, expected) in [
        (&[][..], "exactly one key"),
        (&["a", "b"], "exactly one key"),
    ] {
        let keys = test.keys(PDF, names)?;
        let error = message(test.engine.lineage(test.partition, &keys, &NEVER));
        assert!(error.contains(expected), "{error}");
    }
    let whole = test.facts(PDF, &[("a", "")])?;
    assert!(test.engine.lineage(test.partition, &whole, &NEVER).is_err());
    Ok(())
}

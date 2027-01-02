//! Runs, claims and results.

mod blocking;
mod closures;
mod collisions;
mod files;
mod history;
mod job_queries;
mod lineage;
mod lookups;
mod manual_entries;
mod publishing;
mod sets;

use std::error::Error;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use facts_core::{
    AttemptId, Cardinality, ChangeSet, Chunk, ChunkCounts, Database, DatabaseError,
    DeclarationError, Engine, EngineError, FactBatch, FileMeta, FileOrigin, FolderId, Frontier,
    FrontierOptions, Hash, ImplementationVersion, InputId, JobCounts, Keep, KindId, PartitionId,
    PartitionMode, PropertyId, PropertyRole, PropertyType, RelativePath, RowKind, RuleId, RunId,
    Schema, Timestamp, Value,
};
use facts_sqlite::{OpenMode, OpenOptions, SqliteDatabase};
use facts_test_support::{TempDbFile, init_sqlite, prop};
use rusqlite::Connection;

type TestResult = Result<(), Box<dyn Error>>;

const NOW: Timestamp = Timestamp(1);
static NEVER: AtomicBool = AtomicBool::new(false);

const PDF: KindId = KindId(0);
const PAGE: KindId = KindId(1);
const CLASS: KindId = KindId(2);
const REPORT: KindId = KindId(3);

const CLASSIFY: RuleId = RuleId(0);
const SPLIT: RuleId = RuleId(1);
const SUMMARY: RuleId = RuleId(2);

/// What `classify` reads.
const PAGE_INPUT: InputId = InputId(0);

const NAME: PropertyId = PropertyId(0);
const TEXT: PropertyId = PropertyId(1);

/// `split` makes pages of each PDF, and `classify` one class of each page. `summary` has no anchor.
fn sample_schema(classify_version: u32) -> Result<Schema, Box<dyn Error>> {
    let mut schema = Schema::default();
    for name in ["pdf", "page", "class", "report"] {
        let kind = schema.add_kind(name)?;
        schema.add_property(
            kind,
            prop("name", PropertyType::Text, Keep::Value, PropertyRole::Key),
        )?;
        schema.add_property(
            kind,
            prop(
                "text",
                PropertyType::Text,
                Keep::Value,
                PropertyRole::Required,
            ),
        )?;
    }
    schema.add_partition_property(prop(
        "year",
        PropertyType::Integer,
        Keep::Value,
        PropertyRole::Key,
    ))?;
    let classify = schema.add_rule("classify", ImplementationVersion(classify_version))?;
    schema.add_output(classify, CLASS, Cardinality::One)?;
    schema.add_anchor(classify, "Page", PAGE)?;
    let split = schema.add_rule("split", ImplementationVersion(1))?;
    schema.add_output(split, PAGE, Cardinality::Many)?;
    schema.add_anchor(split, "Pdf", PDF)?;
    let summary = schema.add_rule("summary", ImplementationVersion(1))?;
    schema.add_output(summary, REPORT, Cardinality::Optional)?;
    Ok(schema)
}

const OUTLINE: RuleId = RuleId(3);
const TOTALS: RuleId = RuleId(4);

/// Adds rules that output the same kinds as others: `outline` for each PDF, and `totals` without an
/// anchor.
fn schema_with_shared_kinds(totals_version: u32) -> Result<Schema, Box<dyn Error>> {
    let mut schema = sample_schema(1)?;
    let outline = schema.add_rule("outline", ImplementationVersion(1))?;
    schema.add_anchor(outline, "Pdf", PDF)?;
    let totals = schema.add_rule("totals", ImplementationVersion(totals_version))?;
    for rule in [outline, totals] {
        schema.add_output(rule, CLASS, Cardinality::Many)?;
        schema.add_output(rule, REPORT, Cardinality::Many)?;
    }
    Ok(schema)
}

struct Fixture {
    engine: Engine<SqliteDatabase>,
    partition: PartitionId,
    file: TempDbFile,
}

fn open_database(file: &TempDbFile) -> Result<SqliteDatabase, Box<dyn Error>> {
    init_sqlite()?;
    Ok(SqliteDatabase::open(&OpenOptions {
        path: file.path_str()?,
        password: "",
        vfs: None,
        mode: OpenMode::OpenOrCreate,
        busy_timeout: Duration::from_millis(50),
    })?)
}

fn open(schema: Schema, file: &TempDbFile) -> Result<Engine<SqliteDatabase>, Box<dyn Error>> {
    Ok(Engine::open(open_database(file)?, Arc::new(schema), None)?)
}

impl Fixture {
    fn new() -> Result<Self, Box<dyn Error>> {
        Self::with_schema(sample_schema(1)?)
    }

    fn with_schema(schema: Schema) -> Result<Self, Box<dyn Error>> {
        Self::on(TempDbFile::new("running"), schema)
    }

    fn on(file: TempDbFile, schema: Schema) -> Result<Self, Box<dyn Error>> {
        let mut engine = open(schema, &file)?;
        let partition = open_year(&mut engine, 2026)?;
        Ok(Self {
            engine,
            partition,
            file,
        })
    }

    fn facts(&self, kind: KindId, facts: &[(&str, &str)]) -> Result<FactBatch, Box<dyn Error>> {
        let mut batch = FactBatch::new(self.engine.schema());
        add_facts(&mut batch, kind, facts)?;
        Ok(batch)
    }

    fn record(&mut self, kind: KindId, facts: &[(&str, &str)]) -> TestResult {
        let mut changes = ChangeSet::new(self.engine.schema());
        changes.record(&self.facts(kind, facts)?, "")?;
        self.engine.save(self.partition, &changes, NOW, &NEVER)?;
        Ok(())
    }

    /// The keys of facts with these names.
    fn keys(&self, kind: KindId, names: &[&str]) -> Result<FactBatch, Box<dyn Error>> {
        let mut keys = FactBatch::new(self.engine.schema());
        for name in names {
            keys.add(RowKind::Kind(kind))?;
            keys.set(NAME, Value::Text(name))?;
        }
        Ok(keys)
    }

    fn retract(&mut self, kind: KindId, name: &str) -> TestResult {
        let mut changes = ChangeSet::new(self.engine.schema());
        changes.retract(&self.keys(kind, &[name])?, "")?;
        self.engine.save(self.partition, &changes, NOW, &NEVER)?;
        Ok(())
    }

    fn start(&mut self) -> Result<RunId, EngineError> {
        self.engine.start_run(self.partition, NOW)
    }

    fn frontier(&mut self, run: RunId, rule: RuleId) -> Result<Frontier, EngineError> {
        self.frontier_with(run, rule, &FrontierOptions::default())
    }

    fn frontier_with(
        &mut self,
        run: RunId,
        rule: RuleId,
        options: &FrontierOptions<'_>,
    ) -> Result<Frontier, EngineError> {
        self.engine.frontier(run, rule, options, &NEVER)
    }

    /// Claims all jobs of a rule, or `None` if there are none.
    fn claim(&mut self, run: RunId, rule: RuleId) -> Result<Option<Chunk>, EngineError> {
        let mut frontier = self.frontier(run, rule)?;
        self.engine.claim(&mut frontier, 100, NOW, &NEVER)
    }

    fn require_claim(&mut self, run: RunId, rule: RuleId) -> Result<Chunk, Box<dyn Error>> {
        self.claim(run, rule)?.ok_or_else(|| "no jobs".into())
    }

    fn finish(&mut self, chunk: &mut Chunk) -> Result<ChunkCounts, EngineError> {
        self.engine.finish_chunk(chunk, false, NOW)
    }

    /// Splits each PDF into two pages, whose names start with that of the PDF.
    fn split(&mut self, run: RunId) -> Result<ChunkCounts, Box<dyn Error>> {
        let mut chunk = self.require_claim(run, SPLIT)?;
        for (name, attempt) in named_attempts(&chunk)? {
            let pages = self.facts(
                PAGE,
                &[(&format!("{name}/1"), "one"), (&format!("{name}/2"), "two")],
            )?;
            chunk.complete(attempt, &pages)?;
        }
        Ok(self.finish(&mut chunk)?)
    }

    /// Splits each PDF into the pages of `pages` that are listed with its name.
    fn split_each(&mut self, run: RunId, pages: &[(&str, &[(&str, &str)])]) -> TestResult {
        let mut chunk = self.require_claim(run, SPLIT)?;
        for (name, attempt) in named_attempts(&chunk)? {
            let (_, pages) = pages
                .iter()
                .find(|(pdf, _)| *pdf == name)
                .ok_or("an unexpected job")?;
            chunk.complete(attempt, &self.facts(PAGE, pages)?)?;
        }
        let jobs = u32::try_from(pages.len())?;
        assert_eq!(self.finish(&mut chunk)?, accepted(jobs));
        Ok(())
    }

    /// Splits the only PDF that must be split into these pages.
    fn split_into(&mut self, run: RunId, pages: &[(&str, &str)]) -> TestResult {
        let mut chunk = self.require_claim(run, SPLIT)?;
        for (_, attempt) in named_attempts(&chunk)? {
            chunk.complete(attempt, &self.facts(PAGE, pages)?)?;
        }
        assert_eq!(self.finish(&mut chunk)?, accepted(1));
        Ok(())
    }

    /// Gives each page a class with its own name.
    fn classify(&mut self, run: RunId, text: &str) -> Result<ChunkCounts, Box<dyn Error>> {
        let mut chunk = self.require_claim(run, CLASSIFY)?;
        for (name, attempt) in named_attempts(&chunk)? {
            chunk.complete(attempt, &self.facts(CLASS, &[(&name, text)])?)?;
        }
        Ok(self.finish(&mut chunk)?)
    }

    /// Completes the only job of a rule with these classes and reports.
    fn complete_with(
        &mut self,
        run: RunId,
        rule: RuleId,
        classes: &[(&str, &str)],
        reports: &[(&str, &str)],
    ) -> TestResult {
        let mut chunk = self.require_claim(run, rule)?;
        let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
        let mut facts = self.facts(CLASS, classes)?;
        add_facts(&mut facts, REPORT, reports)?;
        chunk.complete(attempt, &facts)?;
        assert_eq!(self.finish(&mut chunk)?, accepted(1));
        Ok(())
    }

    fn end(&mut self, run: RunId) -> TestResult {
        Ok(self.engine.finish_run(run, NOW)?)
    }

    /// The names and texts of all current facts of a kind.
    fn current(&mut self, kind: KindId) -> Result<Vec<(String, String)>, Box<dyn Error>> {
        let page = self
            .engine
            .current_page(self.partition, kind, None, None, 100, &NEVER)?;
        (0..page.facts.len())
            .map(|row| Ok((text(&page.facts, row, NAME)?, text(&page.facts, row, TEXT)?)))
            .collect()
    }

    /// The names of all current facts of a kind, for the engine and for readers of its view.
    fn names(&mut self, kind: KindId) -> Result<Vec<String>, Box<dyn Error>> {
        let names: Vec<_> = self
            .current(kind)?
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        let connection = Connection::open(self.file.path_str()?)?;
        let sql = format!("SELECT p0 FROM facts_k{}_current ORDER BY _fact_id", kind.0);
        let in_view: Vec<String> = connection
            .prepare(&sql)?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        assert_eq!(names, in_view);
        Ok(names)
    }

    /// How many retractions of a kind are saved.
    fn retractions(&self, kind: KindId) -> Result<i64, Box<dyn Error>> {
        let sql = format!("SELECT SUM(retracted) FROM facts_k{}_versions", kind.0);
        Ok(Connection::open(self.file.path_str()?)?.query_row(&sql, [], |row| row.get(0))?)
    }
}

fn open_year(
    engine: &mut Engine<SqliteDatabase>,
    year: i64,
) -> Result<PartitionId, Box<dyn Error>> {
    let mut key = FactBatch::new(engine.schema());
    key.add(RowKind::PartitionKey)?;
    key.set(PropertyId(0), Value::Integer(year))?;
    Ok(engine.open_partition(&key, PartitionMode::OpenOrCreate)?)
}

fn add_facts(batch: &mut FactBatch, kind: KindId, facts: &[(&str, &str)]) -> TestResult {
    for (name, text) in facts {
        batch.add(RowKind::Kind(kind))?;
        batch.set(NAME, Value::Text(name))?;
        batch.set(TEXT, Value::Text(text))?;
    }
    Ok(())
}

fn text(facts: &FactBatch, row: usize, property: PropertyId) -> Result<String, Box<dyn Error>> {
    match facts.get(row, property) {
        Some(Value::Text(text)) => Ok(text.to_owned()),
        other => Err(format!("expected a text, got {other:?}").into()),
    }
}

/// The attempts of a chunk with the names of their anchor facts.
fn named_attempts(chunk: &Chunk) -> Result<Vec<(String, AttemptId)>, Box<dyn Error>> {
    let anchors = chunk.input_facts(InputId(0)).ok_or("no anchor")?;
    assert_eq!(anchors.len(), chunk.jobs().len());
    (0..)
        .zip(chunk.jobs())
        .map(|(row, job)| Ok((text(anchors, row, NAME)?, job.attempt)))
        .collect()
}

fn accepted(accepted: u32) -> ChunkCounts {
    ChunkCounts {
        accepted,
        ..ChunkCounts::default()
    }
}

fn message<T>(result: Result<T, impl ToString>) -> String {
    result.err().map(|err| err.to_string()).unwrap_or_default()
}

#[test]
fn rules_run_once_from_the_top_down() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", ""), ("b", "")])?;
    let run = test.start()?;
    assert_eq!(
        test.engine.schema().rules_in_order()?,
        [SPLIT, CLASSIFY, SUMMARY]
    );

    assert_eq!(test.split(run)?, accepted(2));
    assert_eq!(test.classify(run, "title")?, accepted(4));
    assert!(test.claim(run, SPLIT)?.is_none());
    assert!(test.claim(run, CLASSIFY)?.is_none());
    test.end(run)?;

    let expected: Vec<_> = ["a/1", "a/2", "b/1", "b/2"]
        .map(|name| (name.to_owned(), "title".to_owned()))
        .into();
    assert_eq!(test.current(CLASS)?, expected);

    // Nothing is left for a later run, also after opening the database again.
    test.engine = open(sample_schema(1)?, &test.file)?;
    let run = test.start()?;
    let counts = test.frontier(run, CLASSIFY)?.counts();
    let expected = JobCounts {
        up_to_date: 4,
        ..JobCounts::default()
    };
    assert_eq!(counts, expected);
    Ok(())
}

#[test]
fn a_frontier_is_claimed_in_chunks_of_the_wanted_size() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", ""), ("b", ""), ("c", "")])?;
    let run = test.start()?;
    let mut frontier = test.frontier(run, SPLIT)?;
    assert_eq!(frontier.counts().to_run, 3);

    let mut names = Vec::new();
    while let Some(mut chunk) = test.engine.claim(&mut frontier, 2, NOW, &NEVER)? {
        let chunk_names = named_attempts(&chunk)?;
        for (_, attempt) in &chunk_names {
            chunk.complete(*attempt, &test.facts(PAGE, &[])?)?;
        }
        test.finish(&mut chunk)?;
        names.push(
            chunk_names
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(names, [vec!["a", "b"], vec!["c"]]);
    assert!(message(test.engine.claim(&mut frontier, 0, NOW, &NEVER)).contains("max_jobs"));
    Ok(())
}

#[test]
fn a_rule_without_an_anchor_has_one_job_in_each_partition() -> TestResult {
    let mut test = Fixture::new()?;
    let run = test.start()?;
    let mut chunk = test.require_claim(run, SUMMARY)?;
    assert_eq!(chunk.jobs().len(), 1);
    assert!(chunk.input_facts(InputId(0)).is_none());
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
    chunk.complete(attempt, &test.facts(REPORT, &[("all", "")])?)?;
    assert_eq!(test.finish(&mut chunk)?, accepted(1));
    assert!(test.claim(run, SUMMARY)?.is_none());

    let other = open_year(&mut test.engine, 2027)?;
    let other_run = test.engine.start_run(other, NOW)?;
    assert!(test.claim(other_run, SUMMARY)?.is_some());
    Ok(())
}

#[test]
fn a_job_waits_for_the_jobs_above_it() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "old"), ("b", "old")])?;
    let run = test.start()?;
    test.split(run)?;
    test.end(run)?;

    // Both pages of `a` are unclassified, but its PDF changed since they were made.
    test.record(PDF, &[("a", "new")])?;
    let run = test.start()?;
    let counts = test.frontier(run, CLASSIFY)?.counts();
    let expected = JobCounts {
        to_run: 2,
        blocked: 2,
        ..JobCounts::default()
    };
    assert_eq!(counts, expected);
    test.split(run)?;
    assert_eq!(test.frontier(run, CLASSIFY)?.counts().to_run, 4);
    Ok(())
}

#[test]
fn a_job_runs_again_after_its_anchor_or_its_version_changed() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", ""), ("b", "")])?;
    let run = test.start()?;
    test.split(run)?;
    test.classify(run, "old")?;
    test.end(run)?;

    test.record(PDF, &[("a", "changed"), ("b", "")])?;
    test.engine = open(sample_schema(2)?, &test.file)?;
    assert!(test.engine.need().is_none());
    let run = test.start()?;
    let to_split = test.frontier(run, SPLIT)?.counts();
    assert_eq!((to_split.to_run, to_split.up_to_date), (1, 1));
    // The new pages are the same as the old ones, so only the new version makes `classify` run.
    test.split(run)?;
    assert_eq!(test.classify(run, "new")?, accepted(4));
    assert_eq!(test.frontier(run, CLASSIFY)?.counts().up_to_date, 4);
    Ok(())
}

#[test]
fn a_result_is_rejected_if_what_its_job_read_changed() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(
        PDF,
        &[("a", "old"), ("b", "old"), ("c", "old"), ("d", "old")],
    )?;
    let run = test.start()?;
    let mut chunk = test.require_claim(run, SPLIT)?;
    test.record(PDF, &[("a", "new"), ("b", "new"), ("d", "new")])?;
    // Changing it back makes a new version, but with the same content.
    test.record(PDF, &[("b", "old")])?;
    test.retract(PDF, "c")?;
    for (name, attempt) in named_attempts(&chunk)? {
        if name == "d" {
            chunk.fail(attempt, "broken", "")?;
        } else {
            chunk.complete(attempt, &test.facts(PAGE, &[(&name, "")])?)?;
        }
    }
    let expected = ChunkCounts {
        accepted: 1,
        rejected: 2,
        failed: 1,
        ..ChunkCounts::default()
    };
    assert_eq!(test.finish(&mut chunk)?, expected);
    assert_eq!(test.current(PAGE)?, [("b".to_owned(), String::new())]);

    // The same run tries `a` and `d` again, because they read something new.
    let expected = JobCounts {
        to_run: 2,
        up_to_date: 1,
        ..JobCounts::default()
    };
    assert_eq!(test.frontier(run, SPLIT)?.counts(), expected);
    assert_eq!(test.split(run)?, accepted(2));
    Ok(())
}

#[test]
fn only_what_a_job_depends_on_makes_it_run_again() -> TestResult {
    type Declare = fn(&mut Schema) -> Result<(), DeclarationError>;
    let by_whole: Declare = |_| Ok(());
    let by_text: Declare =
        |schema| schema.invalidate_when_any_of_these_change(CLASSIFY, PAGE_INPUT, &[TEXT]);
    let by_name: Declare =
        |schema| schema.invalidate_when_any_of_these_change(CLASSIFY, PAGE_INPUT, &[NAME]);
    let by_existence: Declare = |schema| schema.invalidate_only_by_existence(CLASSIFY, PAGE_INPUT);
    for (declare, reruns) in [(by_whole, 1), (by_text, 1), (by_name, 0), (by_existence, 0)] {
        let mut schema = sample_schema(1)?;
        declare(&mut schema)?;
        let mut test = Fixture::with_schema(schema.clone())?;
        test.record(PDF, &[("a", "")])?;
        let run = test.start()?;
        test.split_into(run, &[("a/1", "one"), ("a/2", "two")])?;
        test.classify(run, "")?;
        test.end(run)?;

        // The declaration is saved, so opening the database again finds nothing new.
        test.engine = open(schema, &test.file)?;
        assert!(test.engine.need().is_none());
        test.record(PDF, &[("a", "changed")])?;
        let run = test.start()?;
        test.split_into(run, &[("a/1", "changed"), ("a/2", "two")])?;
        let expected = JobCounts {
            to_run: reruns,
            unchanged: 1 - reruns,
            up_to_date: 1,
            ..JobCounts::default()
        };
        assert_eq!(test.frontier(run, CLASSIFY)?.counts(), expected);
        test.end(run)?;

        // Only the run that made the new version calls it unchanged.
        let run = test.start()?;
        let counts = test.frontier(run, CLASSIFY)?.counts();
        assert_eq!((counts.unchanged, counts.up_to_date), (0, 2 - reruns));
    }
    Ok(())
}

#[test]
fn a_retracted_fact_that_returns_the_same_changes_nothing() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "")])?;
    let run = test.start()?;
    test.split(run)?;
    test.retract(PDF, "a")?;
    assert_eq!(test.frontier(run, SPLIT)?.counts(), JobCounts::default());
    test.record(PDF, &[("a", "")])?;
    assert_eq!(test.frontier(run, SPLIT)?.counts().up_to_date, 1);
    Ok(())
}

#[test]
fn a_job_retracts_what_its_new_result_leaves_out() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "")])?;
    let run = test.start()?;
    test.split_into(run, &[("1", ""), ("2", ""), ("3", "")])?;
    test.classify(run, "")?;

    test.record(PDF, &[("a", "shorter")])?;
    test.split_into(run, &[("2", "")])?;
    assert_eq!(test.names(PAGE)?, ["2"]);
    assert_eq!(test.names(CLASS)?, ["2"]);
    assert_eq!(test.retractions(PAGE)?, 2);
    assert_eq!(test.retractions(CLASS)?, 0);
    assert_eq!(test.frontier(run, CLASSIFY)?.counts().up_to_date, 1);

    // Both pages come back, one of them as it was.
    test.record(PDF, &[("a", "longer")])?;
    test.split_into(run, &[("1", ""), ("2", ""), ("3", "new")])?;
    let counts = test.frontier(run, CLASSIFY)?.counts();
    assert_eq!((counts.unchanged, counts.to_run), (1, 1));
    assert_eq!(test.names(CLASS)?, ["1", "2", "3"]);

    // An empty result leaves out everything.
    test.record(PDF, &[("a", "empty")])?;
    test.split_into(run, &[])?;
    assert_eq!(test.names(PAGE)?, [""; 0]);
    assert_eq!(test.names(CLASS)?, [""; 0]);
    Ok(())
}

#[test]
fn a_job_without_an_accepted_result_retracts_nothing() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", ""), ("b", "")])?;
    let run = test.start()?;
    test.split(run)?;
    let all = ["a/1", "a/2", "b/1", "b/2"];

    // One job fails, and what the other one read changes while it runs.
    test.record(PDF, &[("a", "new"), ("b", "new")])?;
    let mut chunk = test.require_claim(run, SPLIT)?;
    for (name, attempt) in named_attempts(&chunk)? {
        if name == "a" {
            chunk.fail(attempt, "broken", "")?;
        } else {
            chunk.complete(attempt, &test.facts(PAGE, &[])?)?;
        }
    }
    test.record(PDF, &[("b", "newer")])?;
    let counts = test.finish(&mut chunk)?;
    assert_eq!((counts.failed, counts.rejected), (1, 1));
    assert_eq!(test.names(PAGE)?, all);
    Ok(())
}

#[test]
fn rules_that_output_the_same_kind_only_lose_their_own_facts() -> TestResult {
    let mut test = Fixture::with_schema(schema_with_shared_kinds(1)?)?;
    test.record(PDF, &[("a", "")])?;
    let run = test.start()?;
    test.split(run)?;
    test.classify(run, "")?;
    let outline = [("outline", "")];
    let totals = [("totals", "")];
    test.complete_with(run, OUTLINE, &outline, &outline)?;
    test.complete_with(run, TOTALS, &totals, &totals)?;
    assert_eq!(test.names(CLASS)?, ["a/1", "a/2", "outline", "totals"]);

    // One page goes away, and with it only its own class.
    test.record(PDF, &[("a", "shorter")])?;
    test.split_into(run, &[("a/1", "one")])?;
    assert_eq!(test.names(CLASS)?, ["a/1", "outline", "totals"]);

    // Each kind that a job outputs is compared on its own.
    test.complete_with(run, OUTLINE, &[], &outline)?;
    assert_eq!(test.names(CLASS)?, ["a/1", "totals"]);
    assert_eq!(test.names(REPORT)?, ["outline", "totals"]);

    test.retract(PDF, "a")?;
    assert_eq!(test.names(CLASS)?, ["totals"]);
    assert_eq!(test.names(REPORT)?, ["totals"]);
    Ok(())
}

#[test]
fn a_job_without_an_anchor_retracts_only_in_its_partition() -> TestResult {
    let mut test = Fixture::with_schema(schema_with_shared_kinds(1)?)?;
    let first = test.partition;
    let second = open_year(&mut test.engine, 2027)?;
    let both = [("1", ""), ("2", "")];
    for partition in [first, second] {
        test.partition = partition;
        let run = test.start()?;
        test.complete_with(run, TOTALS, &both, &both)?;
        test.end(run)?;
    }

    test.engine = open(schema_with_shared_kinds(2)?, &test.file)?;
    test.partition = first;
    let run = test.start()?;
    test.complete_with(run, TOTALS, &[("2", "")], &[])?;
    for (partition, classes, reports) in [
        (first, vec!["2"], vec![]),
        (second, vec!["1", "2"], vec!["1", "2"]),
    ] {
        test.partition = partition;
        let names = |facts: Vec<(String, String)>| -> Vec<String> {
            facts.into_iter().map(|(name, _)| name).collect()
        };
        assert_eq!(names(test.current(CLASS)?), classes);
        assert_eq!(names(test.current(REPORT)?), reports);
    }
    Ok(())
}

#[test]
fn a_later_job_of_a_chunk_can_output_what_an_earlier_one_left_out() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", ""), ("b", "")])?;
    let run = test.start()?;
    let mut chunk = test.require_claim(run, SPLIT)?;
    for (name, attempt) in named_attempts(&chunk)? {
        let page = if name == "a" { "moved" } else { "other" };
        chunk.complete(attempt, &test.facts(PAGE, &[(page, "")])?)?;
    }
    test.finish(&mut chunk)?;

    test.record(PDF, &[("a", "new"), ("b", "new")])?;
    let mut chunk = test.require_claim(run, SPLIT)?;
    for (name, attempt) in named_attempts(&chunk)? {
        let pages: &[_] = if name == "a" { &[] } else { &[("moved", "")] };
        chunk.complete(attempt, &test.facts(PAGE, pages)?)?;
    }
    assert_eq!(test.finish(&mut chunk)?, accepted(2));
    assert_eq!(test.names(PAGE)?, ["moved"]);

    // It now belongs to the second job, whatever the first one outputs next.
    test.record(PDF, &[("a", "newer")])?;
    test.split_into(run, &[])?;
    assert_eq!(test.names(PAGE)?, ["moved"]);
    test.retract(PDF, "a")?;
    assert_eq!(test.names(PAGE)?, ["moved"]);
    test.retract(PDF, "b")?;
    assert_eq!(test.names(PAGE)?, [""; 0]);
    Ok(())
}

#[test]
fn the_outputs_of_orphaned_jobs_are_not_current() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", ""), ("b", "")])?;
    let run = test.start()?;
    test.split(run)?;
    test.classify(run, "")?;
    let mut chunk = test.require_claim(run, SUMMARY)?;
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;
    chunk.complete(attempt, &test.facts(REPORT, &[("report", "")])?)?;
    test.finish(&mut chunk)?;
    let all = ["a/1", "a/2", "b/1", "b/2"];
    assert_eq!(test.names(CLASS)?, all);

    test.retract(PDF, "a")?;
    assert_eq!(test.names(PAGE)?, ["b/1", "b/2"]);
    assert_eq!(test.names(CLASS)?, ["b/1", "b/2"]);
    assert_eq!(test.names(REPORT)?, ["report"]);
    assert_eq!(test.retractions(PDF)?, 1);
    assert_eq!(test.retractions(PAGE)?, 0);
    assert_eq!(test.frontier(run, CLASSIFY)?.counts().up_to_date, 2);

    test.record(PDF, &[("a", "")])?;
    assert_eq!(test.names(PAGE)?, all);
    assert_eq!(test.names(CLASS)?, all);
    for (rule, jobs) in [(SPLIT, 1), (CLASSIFY, 4)] {
        let counts = test.frontier(run, rule)?.counts();
        assert_eq!((counts.to_run, counts.blocked), (0, 0));
        assert!(counts.up_to_date >= jobs);
    }
    Ok(())
}

#[test]
fn an_orphaned_job_can_neither_be_claimed_nor_finish() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "")])?;
    let run = test.start()?;
    test.split(run)?;
    let mut frontier = test.frontier(run, CLASSIFY)?;
    let mut chunk = test
        .engine
        .claim(&mut frontier, 1, NOW, &NEVER)?
        .ok_or("no jobs")?;
    for (name, attempt) in named_attempts(&chunk)? {
        chunk.complete(attempt, &test.facts(CLASS, &[(&name, "")])?)?;
    }
    // The page itself has no new version.
    test.retract(PDF, "a")?;
    assert_eq!(test.finish(&mut chunk)?.rejected, 1);
    assert!(test.engine.claim(&mut frontier, 1, NOW, &NEVER)?.is_none());
    Ok(())
}

#[test]
fn a_file_counts_by_its_content() -> TestResult {
    let mut schema = sample_schema(1)?;
    let folder = schema.add_input_folder("scans")?;
    let file = schema.add_property(
        PDF,
        prop(
            "file",
            PropertyType::File,
            Keep::Value,
            PropertyRole::Optional,
        ),
    )?;
    assert_eq!(folder, FolderId(0));
    let mut test = Fixture::with_schema(schema)?;
    let run = test.start()?;
    for (path, modified_at, content, reruns) in [
        ("a.pdf", 1, "one", 1),
        ("moved/a.pdf", 1, "one", 0),
        ("moved/a.pdf", 2, "one", 0),
        ("moved/a.pdf", 2, "two", 1),
    ] {
        let mut facts = test.facts(PDF, &[("a", "")])?;
        let meta = FileMeta {
            size: 3,
            modified_at: Timestamp(modified_at),
            hash: Hash::of_bytes(content.as_bytes()),
            hash_again: false,
        };
        facts.set(
            file,
            Value::File {
                origin: FileOrigin::InputFolder("scans"),
                path: RelativePath::new(path)?,
                meta,
            },
        )?;
        let mut changes = ChangeSet::new(test.engine.schema());
        changes.record(&facts, "")?;
        test.engine.save(test.partition, &changes, NOW, &NEVER)?;
        assert_eq!(test.frontier(run, SPLIT)?.counts().to_run, reruns, "{path}");
        if reruns > 0 {
            test.split(run)?;
        }
    }
    Ok(())
}

#[test]
fn a_projection_must_be_valid_and_is_declared_once() -> TestResult {
    let mut schema = sample_schema(1)?;
    let unknown = PropertyId(9);
    for (rule, input, properties, expected) in [
        (CLASSIFY, PAGE_INPUT, &[][..], "at least one property"),
        (
            CLASSIFY,
            PAGE_INPUT,
            &[TEXT, NAME, TEXT],
            "'text' is given twice",
        ),
        (CLASSIFY, PAGE_INPUT, &[unknown], "'page' has no property 9"),
        (CLASSIFY, InputId(1), &[TEXT], "'classify' has no input 1"),
        (RuleId(9), PAGE_INPUT, &[TEXT], "unknown rule id: 9"),
    ] {
        let actual = message(schema.invalidate_when_any_of_these_change(rule, input, properties));
        assert!(actual.contains(expected), "{actual}");
    }
    let mut reordered = schema.clone();
    schema.invalidate_when_any_of_these_change(CLASSIFY, PAGE_INPUT, &[TEXT, NAME])?;
    reordered.invalidate_when_any_of_these_change(CLASSIFY, PAGE_INPUT, &[NAME, TEXT])?;
    assert_eq!(schema.rules(), reordered.rules());
    let second = schema.invalidate_when_any_of_these_change(CLASSIFY, PAGE_INPUT, &[TEXT]);
    assert!(message(second).contains("already declared"));
    let second = schema.invalidate_only_by_existence(CLASSIFY, PAGE_INPUT);
    assert!(message(second).contains("already declared"));
    Ok(())
}

#[test]
fn a_frontier_opens_while_another_connection_writes() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "")])?;
    let run = test.start()?;
    let other = Connection::open(test.file.path_str()?)?;
    other.execute_batch("BEGIN IMMEDIATE")?;
    assert_eq!(test.frontier(run, SPLIT)?.counts().to_run, 1);
    Ok(())
}

#[test]
fn damage_to_what_jobs_read_is_found() -> TestResult {
    // Each time, `a` was split and then changed, so its two versions are compared.
    for damage in [
        "UPDATE facts_k0_versions SET p1 = 'hacked'",
        "UPDATE facts_k0_versions SET p1_fp = x'00'",
        "UPDATE facts_k0_versions SET integrity = zeroblob(32)",
        "UPDATE facts_k0_versions SET retracted = 2",
        "UPDATE facts_k1_versions SET attempt_id = 999999",
        // `classify` does not output pages.
        "UPDATE facts_k1_versions SET made_by_rule = 0",
        "UPDATE facts_k1_versions SET made_by_anchor_id = NULL",
        "DELETE FROM facts_observations",
        "INSERT INTO facts_observations
         SELECT attempt_id, input_position, 999999, projection FROM facts_observations",
        // The rule at position 2 has no anchor.
        "UPDATE facts_attempts SET rule_position = 2, anchor_id = (SELECT partition_id FROM facts_runs)",
    ] {
        let mut schema = sample_schema(1)?;
        schema.invalidate_only_by_existence(SPLIT, InputId(0))?;
        let mut test = Fixture::with_schema(schema)?;
        test.record(PDF, &[("a", "old")])?;
        let run = test.start()?;
        test.split_into(run, &[("a", "")])?;
        test.record(PDF, &[("a", "new")])?;

        let conn = Connection::open(test.file.path_str()?)?;
        conn.pragma_update(None, "foreign_keys", false)?;
        conn.execute(damage, [])?;
        let is_damaged = [SPLIT, CLASSIFY, SUMMARY].into_iter().any(|rule| {
            matches!(
                test.frontier(run, rule),
                Err(EngineError::Database(DatabaseError::Damaged { .. }))
            )
        });
        assert!(is_damaged, "{damage}");
    }
    Ok(())
}

#[test]
fn stray_properties_of_an_input_are_damage() -> TestResult {
    for input in [0, 7] {
        let test = Fixture::new()?;
        Connection::open(test.file.path_str()?)?.execute(
            "INSERT INTO facts_rule_input_properties VALUES (0, ?1, 1)",
            [input],
        )?;
        let opened = Engine::open(
            open_database(&test.file)?,
            Arc::new(sample_schema(1)?),
            None,
        );
        assert!(matches!(
            opened,
            Err(EngineError::Database(DatabaseError::Damaged { .. }))
        ));
    }
    Ok(())
}

#[test]
fn a_claim_leaves_out_what_no_longer_must_run() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", ""), ("b", "")])?;
    let run = test.start()?;
    let mut frontier = test.frontier(run, SPLIT)?;
    test.retract(PDF, "a")?;

    // The first claim finds only the retracted fact, so it goes on.
    let chunk = test
        .engine
        .claim(&mut frontier, 1, NOW, &NEVER)?
        .ok_or("no jobs")?;
    let names: Vec<_> = named_attempts(&chunk)?
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, ["b"]);
    Ok(())
}

#[test]
fn a_failed_job_is_tried_once_in_each_run() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", ""), ("b", "")])?;
    let run = test.start()?;
    let mut chunk = test.require_claim(run, SPLIT)?;
    let (_, attempt) = named_attempts(&chunk)?.into_iter().next().ok_or("no job")?;
    chunk.fail(attempt, "unreadable", "page 3")?;
    // The other job reports nothing, which is a failure too.
    let expected = ChunkCounts {
        failed: 2,
        ..ChunkCounts::default()
    };
    assert_eq!(test.finish(&mut chunk)?, expected);
    assert!(test.claim(run, SPLIT)?.is_none());
    assert_eq!(test.frontier(run, SPLIT)?.counts().failed_before, 2);
    test.end(run)?;

    let run = test.start()?;
    assert_eq!(test.split(run)?, accepted(2));
    Ok(())
}

#[test]
fn a_cancelled_chunk_saves_the_results_it_has() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", ""), ("b", "")])?;
    let run = test.start()?;
    let mut chunk = test.require_claim(run, SPLIT)?;
    let (_, attempt) = named_attempts(&chunk)?.into_iter().next().ok_or("no job")?;
    chunk.complete(attempt, &test.facts(PAGE, &[("a/1", "")])?)?;
    let counts = test.engine.finish_chunk(&mut chunk, true, NOW)?;
    let expected = ChunkCounts {
        accepted: 1,
        cancelled: 1,
        ..ChunkCounts::default()
    };
    assert_eq!(counts, expected);
    assert_eq!(test.current(PAGE)?.len(), 1);

    // Only a later run offers the cancelled job.
    assert!(test.claim(run, SPLIT)?.is_none());
    test.engine.cancel_run(run, NOW)?;
    let run = test.start()?;
    assert_eq!(test.require_claim(run, SPLIT)?.jobs().len(), 1);
    Ok(())
}

#[test]
fn wrong_results_are_refused_and_change_nothing() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "")])?;
    let run = test.start()?;
    test.split(run)?;
    let mut chunk = test.require_claim(run, CLASSIFY)?;
    let attempt = chunk.jobs().first().ok_or("no job")?.attempt;

    let mut incomplete = FactBatch::new(test.engine.schema());
    incomplete.add(RowKind::Kind(CLASS))?;
    incomplete.set(NAME, Value::Text("a"))?;
    let duplicate = test.facts(CLASS, &[("a", "1"), ("a", "2")])?;
    for (facts, expected) in [
        (test.facts(CLASS, &[])?, "exactly one"),
        (test.facts(CLASS, &[("a", ""), ("b", "")])?, "exactly one"),
        (duplicate, "same key"),
        (
            test.facts(PAGE, &[("a", "")])?,
            "does not output kind 'page'",
        ),
        (incomplete, "missing Required property 'text'"),
    ] {
        let actual = message(chunk.complete(attempt, &facts));
        assert!(actual.contains(expected), "{actual}");
    }

    let good = test.facts(CLASS, &[("a", "")])?;
    assert!(message(chunk.complete(AttemptId(9999), &good)).contains("not in this chunk"));
    chunk.complete(attempt, &good)?;
    assert!(message(chunk.complete(attempt, &good)).contains("already has"));
    assert!(message(chunk.fail(attempt, "late", "")).contains("already has"));
    test.finish(&mut chunk)?;
    assert!(message(chunk.fail(attempt, "late", "")).contains("already ended"));
    assert!(message(test.finish(&mut chunk)).contains("already ended"));
    Ok(())
}

#[test]
fn a_chunk_that_could_not_be_saved_stays_open() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", "")])?;
    let run = test.start()?;
    let mut chunk = test.require_claim(run, SPLIT)?;
    for (_, attempt) in named_attempts(&chunk)? {
        chunk.complete(attempt, &test.facts(PAGE, &[("a/1", "")])?)?;
    }

    let mut other = open_database(&test.file)?;
    other.begin()?;
    let result = test.finish(&mut chunk);
    assert!(matches!(
        result,
        Err(EngineError::Database(DatabaseError::Busy))
    ));
    other.roll_back()?;
    assert_eq!(test.finish(&mut chunk)?, accepted(1));
    Ok(())
}

#[test]
fn a_partition_has_one_open_run_with_one_open_chunk() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", ""), ("b", "")])?;
    let run = test.start()?;
    assert!(matches!(test.start(), Err(EngineError::RunAlreadyOpen(open)) if open == run));

    let mut frontier = test.frontier(run, SPLIT)?;
    let mut chunk = test
        .engine
        .claim(&mut frontier, 1, NOW, &NEVER)?
        .ok_or("no jobs")?;
    let second = test.engine.claim(&mut frontier, 1, NOW, &NEVER);
    assert!(message(second).contains("open chunk"));
    assert!(message(test.frontier(run, SPLIT)).contains("open chunk"));
    assert!(message(test.end(run)).contains("open chunk"));

    // Cancelling the run ends the chunk too.
    test.engine.cancel_run(run, NOW)?;
    assert!(message(test.finish(&mut chunk)).contains("already ended"));
    assert!(message(test.frontier(run, SPLIT)).contains("already ended"));
    assert!(message(test.end(run)).contains("already ended"));
    let run = test.start()?;
    assert_eq!(test.frontier(run, SPLIT)?.counts().to_run, 2);
    Ok(())
}

/// The ending of a run or an attempt, as saved, and whether it has an end time.
type SavedEnding = (Option<i64>, bool);

/// The endings of all runs or attempts.
fn saved_endings(test: &Fixture, table: &str) -> Result<Vec<SavedEnding>, Box<dyn Error>> {
    let conn = Connection::open(test.file.path_str()?)?;
    let sql = format!("SELECT ending, ended_at IS NOT NULL FROM {table} ORDER BY 1, 2");
    let mut statement = conn.prepare(&sql)?;
    let endings = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(endings.collect::<Result<_, _>>()?)
}

#[test]
fn a_run_without_a_living_process_is_interrupted() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", ""), ("b", "")])?;
    let dead = test.start()?;
    let _chunk = test.require_claim(dead, SPLIT)?;

    let other = open(sample_schema(1)?, &test.file)?;
    let mut first = std::mem::replace(&mut test.engine, other);
    assert!(matches!(test.start(), Err(EngineError::RunAlreadyOpen(open)) if open == dead));
    assert!(message(test.end(dead)).contains("does not have run"));
    let cancelled = test.engine.cancel_run(dead, NOW);
    assert!(message(cancelled).contains("does not have run"));
    // Other partitions have locks of their own.
    let next_year = open_year(&mut first, 2027)?;
    let other_run = first.start_run(next_year, NOW)?;
    first.finish_run(other_run, NOW)?;

    // Dropping an engine releases its locks and saves nothing, just like the end of its process.
    drop(first);
    let run = test.start()?;
    assert_eq!(
        saved_endings(&test, "facts_runs")?,
        [(None, false), (Some(1), true), (Some(3), false)]
    );
    assert_eq!(
        saved_endings(&test, "facts_attempts")?,
        [(Some(5), false), (Some(5), false)]
    );
    assert!(message(test.frontier(dead, SPLIT)).contains("already ended"));
    assert_eq!(test.split(run)?, accepted(2));
    test.end(run)
}

#[test]
fn a_start_waits_for_the_lock_of_a_run_that_just_ended() -> TestResult {
    let mut test = Fixture::new()?;
    let run = test.start()?;
    test.end(run)?;
    let path = format!("{}.facts/locks/{}", test.file.path_str()?, test.partition.0);
    let lock = File::open(path)?;
    lock.lock()?;
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(lock);
        });
        test.start()
    })?;
    Ok(())
}

#[test]
fn a_run_that_could_not_be_cancelled_is_given_up() -> TestResult {
    let mut test = Fixture::new()?;
    let run = test.start()?;
    let other = Connection::open(test.file.path_str()?)?;
    other.execute_batch("BEGIN IMMEDIATE")?;
    assert!(matches!(
        test.engine.cancel_run(run, NOW),
        Err(EngineError::Database(DatabaseError::Busy))
    ));
    other.execute_batch("ROLLBACK")?;
    assert!(message(test.end(run)).contains("does not have run"));
    test.start()?;
    assert_eq!(
        saved_endings(&test, "facts_runs")?,
        [(None, false), (Some(3), false)]
    );
    Ok(())
}

#[test]
fn a_lock_file_that_cannot_be_used_is_an_error() -> TestResult {
    let mut test = Fixture::new()?;
    let folder = format!("{}.facts", test.file.path_str()?);
    let name = Path::new(&folder).file_name().ok_or("no name")?;
    let name = name.to_string_lossy().into_owned();
    std::fs::write(&folder, "in the way")?;
    let result = test.start();
    std::fs::remove_file(&folder)?;
    assert!(
        matches!(result, Err(EngineError::EngineFile { path, .. }) if path.to_string_lossy().contains(&name))
    );
    assert_eq!(saved_endings(&test, "facts_runs")?, []);
    test.start()?;
    Ok(())
}

#[test]
fn a_database_in_memory_needs_no_lock() -> TestResult {
    init_sqlite()?;
    let database = SqliteDatabase::open(&OpenOptions {
        path: ":memory:",
        password: "",
        vfs: None,
        mode: OpenMode::OpenOrCreate,
        busy_timeout: Duration::ZERO,
    })?;
    assert_eq!(database.engine_folder(), None);
    let mut engine = Engine::open(database, Arc::new(sample_schema(1)?), None)?;
    let year = open_year(&mut engine, 2026)?;
    let run = engine.start_run(year, NOW)?;
    let second = engine.start_run(year, NOW);
    assert!(matches!(second, Err(EngineError::RunAlreadyOpen(open)) if open == run));
    engine.cancel_run(run, NOW)?;
    engine.start_run(year, NOW)?;
    Ok(())
}

const CHILD_DATABASE: &str = "FACTS_TEST_DATABASE_OF_KILLED_PROCESS";
const CHILD_IS_READY: &str = "claimed a chunk";

/// Runs only in the process that the next test starts. It claims a chunk and then waits to be killed.
#[test]
#[ignore = "the test of a killed process starts it"]
#[expect(clippy::print_stdout, reason = "the other process waits for this line")]
fn claim_and_wait_to_be_killed() -> TestResult {
    init_sqlite()?;
    let path = std::env::var(CHILD_DATABASE)?;
    let database = SqliteDatabase::open(&OpenOptions {
        path: &path,
        password: "",
        vfs: None,
        mode: OpenMode::OpenExisting,
        busy_timeout: Duration::from_secs(5),
    })?;
    let mut engine = Engine::open(database, Arc::new(sample_schema(1)?), None)?;
    let year = open_year(&mut engine, 2026)?;
    let run = engine.start_run(year, NOW)?;
    let mut frontier = engine.frontier(run, SPLIT, &FrontierOptions::default(), &NEVER)?;
    let _chunk = engine
        .claim(&mut frontier, 1, NOW, &NEVER)?
        .ok_or("no jobs")?;
    println!("{CHILD_IS_READY}");
    std::thread::sleep(Duration::from_mins(1));
    Err("nobody killed this process".into())
}

#[test]
fn the_next_run_carries_on_after_a_process_was_killed() -> TestResult {
    let mut test = Fixture::new()?;
    test.record(PDF, &[("a", ""), ("b", "")])?;
    let mut child = Command::new(std::env::current_exe()?)
        .args([
            "claim_and_wait_to_be_killed",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env(CHILD_DATABASE, test.file.path_str()?)
        .stdout(Stdio::piped())
        .spawn()?;
    let output = child.stdout.take().ok_or("no output")?;
    let is_ready = BufReader::new(output)
        .lines()
        .map_while(Result::ok)
        .any(|line| line.contains(CHILD_IS_READY));
    let while_alive = test.start();
    let killed = child.kill();
    child.wait()?;
    assert!(is_ready);
    killed?;
    assert!(matches!(while_alive, Err(EngineError::RunAlreadyOpen(_))));

    let run = test.start()?;
    assert_eq!(
        saved_endings(&test, "facts_runs")?,
        [(None, false), (Some(3), false)]
    );
    assert_eq!(saved_endings(&test, "facts_attempts")?, [(Some(5), false)]);
    assert_eq!(test.split(run)?, accepted(2));
    test.end(run)
}

#[test]
fn the_host_cannot_change_a_kind_that_a_rule_outputs() -> TestResult {
    let test = Fixture::new()?;
    let mut changes = ChangeSet::new(test.engine.schema());
    let pages = test.facts(PAGE, &[("a", "")])?;
    for result in [changes.record(&pages, ""), changes.rescan(PAGE, &pages, "")] {
        assert!(message(result).contains("rule 'split' outputs them: add a manual entry"));
    }
    Ok(())
}

#[test]
fn rules_are_checked_when_declared_and_when_opening() -> TestResult {
    let mut schema = sample_schema(1)?;
    assert!(message(schema.add_rule("split", ImplementationVersion(1))).contains("duplicate rule"));
    assert!(message(schema.add_rule("", ImplementationVersion(1))).contains("must not be empty"));
    assert!(message(schema.add_rule("new", ImplementationVersion(0))).contains("at least 1"));
    let twice = schema.add_output(SPLIT, PAGE, Cardinality::One);
    assert!(message(twice).contains("outputs kind 'page' twice"));
    let unknown = schema.add_output(SPLIT, KindId(99), Cardinality::One);
    assert!(message(unknown).contains("unknown kind"));
    let unknown = schema.add_output(RuleId(99), PAGE, Cardinality::One);
    assert!(message(unknown).contains("unknown rule"));
    let second = schema.add_anchor(SPLIT, "Other", PDF);
    assert!(message(second).contains("already has the anchor 'Pdf'"));

    let mut without_output = schema.clone();
    without_output.add_rule("useless", ImplementationVersion(1))?;
    assert!(message(without_output.validate()).contains("'useless' outputs no fact kind"));

    // Not part of the cycle, but it waits for it.
    let after = schema.add_rule("after", ImplementationVersion(1))?;
    schema.add_output(after, REPORT, Cardinality::Many)?;
    schema.add_anchor(after, "Class", CLASS)?;
    let back = schema.add_rule("back", ImplementationVersion(1))?;
    schema.add_output(back, PDF, Cardinality::One)?;
    schema.add_anchor(back, "Class", CLASS)?;
    let cycle = message(schema.validate());
    assert!(cycle.contains("depends on itself"), "{cycle}");
    for name in ["'split'", "'classify'", "'back'"] {
        assert!(cycle.contains(name), "{cycle}");
    }
    assert!(!cycle.contains("'after'"), "{cycle}");
    Ok(())
}

#[test]
fn other_rules_need_a_migration() -> TestResult {
    let test = Fixture::new()?;
    let mut more = sample_schema(1)?;
    let rule = more.add_rule("extra", ImplementationVersion(1))?;
    more.add_output(rule, REPORT, Cardinality::Many)?;
    let mut other_outputs = sample_schema(1)?;
    other_outputs.add_output(SUMMARY, CLASS, Cardinality::Many)?;
    let mut other_inputs = sample_schema(1)?;
    other_inputs.add_anchor(SUMMARY, "Pdf", PDF)?;
    let mut other_projection = sample_schema(1)?;
    other_projection.invalidate_only_by_existence(CLASSIFY, PAGE_INPUT)?;
    for (schema, expected) in [
        (more, "rule 'extra' is new"),
        (other_outputs, "rule 'summary' was saved with other outputs"),
        (other_inputs, "rule 'summary' was saved with other inputs"),
        (
            other_projection,
            "rule 'classify' was saved with other inputs",
        ),
    ] {
        let mut engine = open(schema, &test.file)?;
        assert_eq!(engine.need(), Some(facts_core::Need::Migration));
        assert!(message(engine.migrate()).contains(expected));
    }
    Ok(())
}

#[test]
fn nothing_disappears_below_a_damaged_derived_fact() -> TestResult {
    for damage in [
        "UPDATE facts_k1_versions SET is_current = 0",
        "DELETE FROM facts_k1_versions",
    ] {
        let mut test = Fixture::new()?;
        test.record(PDF, &[("a", "")])?;
        let run = test.start()?;
        test.split(run)?;
        test.classify(run, "Iom")?;
        Connection::open(test.file.path_str()?)?.execute(damage, [])?;

        assert!(test.names(PAGE).is_err(), "{damage}");
        assert_eq!(test.names(CLASS)?, ["a/1", "a/2"], "{damage}");
    }
    Ok(())
}

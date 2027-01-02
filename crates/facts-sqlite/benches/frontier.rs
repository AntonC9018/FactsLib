//! Times asking what is stale. Run it with `cargo bench --package facts-sqlite`.
//!
//! The database is that of a cohort: each PDF is split into pages, and each page gets a class.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use facts_core::{
    Cardinality, ChangeSet, Engine, FactBatch, FrontierOptions, ImplementationVersion, InputId,
    JobCounts, Keep, KindId, PartitionId, PartitionMode, PropertyId, PropertyRole, PropertyType,
    RowKind, RuleId, RunId, Schema, Timestamp, Value,
};
use facts_sqlite::{OpenMode, OpenOptions, SqliteDatabase};
use facts_test_support::{TempDbFile, init_sqlite, prop};

type BenchResult<T = ()> = Result<T, Box<dyn Error>>;

const PDFS: i64 = 200;
const PAGES_OF_PDF: i64 = 100;
const REPEATS: usize = 10;

const NOW: Timestamp = Timestamp(1);
static NEVER: AtomicBool = AtomicBool::new(false);

const PDF: KindId = KindId(0);
const PAGE: KindId = KindId(1);
const CLASS: KindId = KindId(2);
const SPLIT: RuleId = RuleId(0);
const CLASSIFY: RuleId = RuleId(1);
const KEY: PropertyId = PropertyId(0);
const TEXT: PropertyId = PropertyId(1);

struct Cohort {
    engine: Engine<SqliteDatabase>,
    partition: PartitionId,
}

fn main() -> BenchResult {
    init_sqlite()?;
    let file = TempDbFile::new("bench");
    let mut cohort = Cohort::new(&file)?;
    cohort.record_pdfs(PDFS, "first")?;
    let run = cohort.engine.start_run(cohort.partition, NOW)?;
    cohort.run_jobs(run, SPLIT, "")?;
    cohort.report(run, "no page has a class")?;
    cohort.run_jobs(run, CLASSIFY, "")?;
    cohort.report(run, "nothing changed")?;

    // Splitting again writes new versions of the pages, so that what they say must be compared.
    cohort.record_pdfs(2, "second")?;
    cohort.run_jobs(run, SPLIT, "few")?;
    cohort.report(run, "1% of the pages changed")?;
    cohort.run_jobs(run, CLASSIFY, "")?;
    cohort.record_pdfs(PDFS, "third")?;
    cohort.report(run, "all PDFs changed")?;
    cohort.run_jobs(run, SPLIT, "all")?;
    cohort.report(run, "all pages changed")?;
    cohort.engine.cancel_run(run, NOW)?;
    Ok(())
}

impl Cohort {
    fn new(file: &TempDbFile) -> BenchResult<Self> {
        let mut schema = Schema::default();
        for name in ["pdf", "page", "class"] {
            let kind = schema.add_kind(name)?;
            let key = prop("key", PropertyType::Integer, Keep::Value, PropertyRole::Key);
            schema.add_property(kind, key)?;
            let text = prop(
                "text",
                PropertyType::Text,
                Keep::Value,
                PropertyRole::Required,
            );
            schema.add_property(kind, text)?;
        }
        let split = schema.add_rule("split", ImplementationVersion(1))?;
        schema.add_output(split, PAGE, Cardinality::Many)?;
        schema.add_anchor(split, "Pdf", PDF)?;
        let classify = schema.add_rule("classify", ImplementationVersion(1))?;
        schema.add_output(classify, CLASS, Cardinality::One)?;
        schema.add_anchor(classify, "Page", PAGE)?;
        let year = prop(
            "year",
            PropertyType::Integer,
            Keep::Value,
            PropertyRole::Key,
        );
        schema.add_partition_property(year)?;

        let database = SqliteDatabase::open(&OpenOptions {
            path: file.path_str()?,
            password: "",
            vfs: None,
            mode: OpenMode::OpenOrCreate,
            busy_timeout: Duration::ZERO,
        })?;
        let mut engine = Engine::open(database, Arc::new(schema), None)?;
        let mut key = FactBatch::new(engine.schema());
        key.add(RowKind::PartitionKey)?;
        key.set(KEY, Value::Integer(2026))?;
        let partition = engine.open_partition(&key, PartitionMode::Create)?;
        Ok(Self { engine, partition })
    }

    fn record_pdfs(&mut self, count: i64, text: &str) -> BenchResult {
        let mut pdfs = FactBatch::new(self.engine.schema());
        for pdf in 0..count {
            add_fact(&mut pdfs, PDF, pdf, text)?;
        }
        let mut changes = ChangeSet::new(self.engine.schema());
        changes.record(&pdfs, "")?;
        self.engine.save(self.partition, &changes, NOW, &NEVER)?;
        Ok(())
    }

    /// Runs all jobs of `rule` that must run. Their results say `text`.
    fn run_jobs(&mut self, run: RunId, rule: RuleId, text: &str) -> BenchResult {
        let mut frontier = self
            .engine
            .frontier(run, rule, &FrontierOptions::default(), &NEVER)?;
        while let Some(mut chunk) = self.engine.claim(&mut frontier, 1000, NOW, &NEVER)? {
            let attempts: Vec<_> = chunk.jobs().iter().map(|job| job.attempt).collect();
            for (row, attempt) in attempts.into_iter().enumerate() {
                let Some(Value::Integer(key)) = chunk
                    .input_facts(InputId(0))
                    .and_then(|anchors| anchors.get(row, KEY))
                else {
                    return Err("an anchor has no key".into());
                };
                let mut result = FactBatch::new(self.engine.schema());
                if rule == SPLIT {
                    let first = key.saturating_mul(PAGES_OF_PDF);
                    for page in first..first.saturating_add(PAGES_OF_PDF) {
                        add_fact(&mut result, PAGE, page, text)?;
                    }
                } else {
                    add_fact(&mut result, CLASS, key, text)?;
                }
                chunk.complete(attempt, &result)?;
            }
            self.engine.finish_chunk(&mut chunk, false, NOW)?;
        }
        Ok(())
    }

    /// Prints how long it takes to find the jobs of `classify` that must run.
    #[expect(clippy::print_stdout, reason = "this is what the program is for")]
    fn report(&mut self, run: RunId, what: &str) -> BenchResult {
        let mut times = Vec::with_capacity(REPEATS);
        let mut counts = JobCounts::default();
        for _ in 0..REPEATS {
            let start = Instant::now();
            counts = self
                .engine
                .frontier(run, CLASSIFY, &FrontierOptions::default(), &NEVER)?
                .counts();
            times.push(start.elapsed());
        }
        times.sort_unstable();
        let median = times.get(REPEATS / 2).ok_or("nothing was timed")?;
        println!("{what}: {median:.1?}, {counts:?}");
        Ok(())
    }
}

fn add_fact(facts: &mut FactBatch, kind: KindId, key: i64, text: &str) -> BenchResult {
    facts.add(RowKind::Kind(kind))?;
    facts.set(KEY, Value::Integer(key))?;
    facts.set(TEXT, Value::Text(text))?;
    Ok(())
}

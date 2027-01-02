//! What jobs would read now: their anchors, and what their lookups find.

use std::collections::{HashMap, HashSet};
use std::hash::Hash as MapKey;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::batch::{BatchRow, FactBatch, ValueError};
use crate::database::{Database, Search};
use crate::engine::check_cancelled;
use crate::error::EngineError;
use crate::job_queries::Detail;
use crate::lookup::Comparison;
use crate::projection::hash_projection;
use crate::rules::{Input, InputId, InputRole, Rule};
use crate::runs::{Observation, Observed, StoredJob, StoredMatch};
use crate::save_plan::{check_count, key_of};
use crate::schema::{FactId, Kind, KindId, PartitionId, PropertyId, Schema};
use crate::validation::{rows_of, value_of};
use crate::value::{Fingerprint, Hash, Hasher, Timestamp, Value};

/// A failure names at most this many of the facts that a lookup found.
const MAX_NAMED_MATCHES: usize = 10;

/// Where facts are read from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place<'a> {
    pub(crate) schema: &'a Arc<Schema>,
    pub(crate) partition: PartitionId,
}

/// What the jobs of a chunk read for one input.
#[derive(Debug)]
pub(crate) struct InputFacts {
    pub(crate) facts: Arc<FactBatch>,
    /// The rows of the first job, then those of the next one, and so on.
    rows: Vec<usize>,
    /// Which of `rows` each job has.
    rows_of_jobs: Vec<Range<usize>>,
}

impl InputFacts {
    /// Returns the rows that the job with this position reads.
    pub(crate) fn rows_of(&self, job: usize) -> &[usize] {
        self.rows_of_jobs
            .get(job)
            .and_then(|range| self.rows.get(range.clone()))
            .unwrap_or_default()
    }
}

/// What a job would read for one input.
#[derive(Debug, Clone)]
pub(crate) enum Reading {
    /// The lookup searches with an input that found several facts instead of one, or was not searched
    /// itself.
    NotSearched,
    Nothing,
    Found(StoredMatch),
    /// All facts of a set, sorted by their ids. An empty set is `Nothing`.
    Set(Arc<Vec<StoredMatch>>),
    /// At least two, where the job needs one. Jobs that search for the same share them.
    Several(Arc<Vec<StoredMatch>>),
}

impl Reading {
    /// Returns what a job reads for a set with these facts, which are sorted by their ids.
    pub(crate) fn of_set(facts: Vec<StoredMatch>) -> Self {
        if facts.is_empty() {
            Self::Nothing
        } else {
            Self::Set(Arc::new(facts))
        }
    }

    /// Returns the facts found, including all of several.
    pub(crate) fn all_facts(&self) -> &[StoredMatch] {
        match self {
            Self::Several(matches) => matches,
            Self::NotSearched | Self::Nothing | Self::Found(_) | Self::Set(_) => self.facts(),
        }
    }

    /// Returns the facts that the job gets.
    pub(crate) fn facts(&self) -> &[StoredMatch] {
        match self {
            Self::NotSearched | Self::Nothing | Self::Several(_) => &[],
            Self::Found(found) => std::slice::from_ref(found),
            Self::Set(facts) => facts,
        }
    }
}

/// What a job would read.
#[derive(Debug, Default)]
pub(crate) struct JobReading {
    /// One for each input of the rule.
    inputs: Vec<Reading>,
    /// One for each lookup that was searched.
    pub(crate) searches: Vec<Search>,
    /// The lookups that lack something that the rule needs.
    pub(crate) missing: Vec<Missing>,
}

/// A lookup that lacks something that the rule needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Missing {
    pub(crate) input: InputId,
    /// The facts of earlier sets that no fact was found for. It is empty if nothing at all was found
    /// where something must be, and for [`Detail::Summary`].
    pub(crate) without_match: Vec<(KindId, FactId)>,
}

impl JobReading {
    pub(crate) fn is_blocked(&self) -> bool {
        !self.missing.is_empty()
    }

    pub(crate) fn inputs(&self) -> impl Iterator<Item = (InputId, &Reading)> {
        (0..=u32::MAX).map(InputId).zip(&self.inputs)
    }

    pub(crate) fn input(&self, id: InputId) -> &Reading {
        self.inputs.get(id.index()).unwrap_or(&Reading::NotSearched)
    }

    /// Adds what the next input reads.
    pub(crate) fn add(&mut self, reading: Reading) {
        self.inputs.push(reading);
    }

    /// Adds that the lookup `input` blocks the job. `without_match` can have a fact several times.
    pub(crate) fn add_missing(&mut self, input: InputId, without_match: Vec<(KindId, FactId)>) {
        self.missing.push(Missing {
            input,
            without_match: unique(without_match.into_iter()),
        });
    }

    /// The facts that the job gets, with the inputs that read them.
    pub(crate) fn found(&self) -> impl Iterator<Item = (InputId, FactId)> {
        self.inputs().flat_map(|(input, reading)| {
            let facts = reading.facts().iter();
            facts.map(move |found| (input, found.fact))
        })
    }

    /// The facts found, including all of several.
    pub(crate) fn facts(&self) -> impl Iterator<Item = &StoredMatch> {
        self.inputs.iter().flat_map(Reading::all_facts)
    }

    /// Returns the first lookup that finds several facts, with these facts.
    pub(crate) fn several(&self) -> Option<(InputId, &[StoredMatch])> {
        self.inputs().find_map(|(input, reading)| match reading {
            Reading::Several(matches) => Some((input, matches.as_slice())),
            Reading::NotSearched | Reading::Nothing | Reading::Found(_) | Reading::Set(_) => None,
        })
    }

    /// Returns what an attempt saves that reads this.
    pub(crate) fn observations(
        &self,
        projections: &Projections,
    ) -> Result<Vec<Observation>, EngineError> {
        let mut observations = Vec::new();
        for (input, reading) in self.inputs() {
            let nothing_read = match reading {
                Reading::NotSearched | Reading::Found(_) | Reading::Set(_) => None,
                Reading::Nothing => Some(Observed::Nothing),
                Reading::Several(_) => Some(Observed::Several),
            };
            observations.extend(nothing_read.map(|outcome| Observation { input, outcome }));
            for found in reading.facts() {
                let projection = projections.get(input, found.fact).ok_or_else(|| {
                    EngineError::internal(format!("fact {} has no projection", found.fact.0))
                })?;
                observations.push(Observation {
                    input,
                    outcome: Observed::Found {
                        fact: found.fact,
                        version: found.version,
                        projection,
                    },
                });
            }
        }
        Ok(observations)
    }
}

/// The current projections of facts, by the inputs that read them.
#[derive(Debug, Default)]
pub(crate) struct Projections(HashMap<(InputId, FactId), Hash>);

impl Projections {
    pub(crate) fn get(&self, input: InputId, fact: FactId) -> Option<Hash> {
        self.0.get(&(input, fact)).copied()
    }
}

/// Reads one partition for the jobs of one rule.
#[derive(Debug)]
pub(crate) struct Reader<'a, D> {
    pub(crate) database: &'a mut D,
    pub(crate) schema: &'a Arc<Schema>,
    pub(crate) partition: PartitionId,
    pub(crate) rule: &'a Rule,
    pub(crate) detail: Detail,
    pub(crate) cancelled: &'a AtomicBool,
}

impl<'a, D: Database> Reader<'a, D> {
    /// Returns what each of `jobs` would read now.
    pub(crate) fn read(&mut self, jobs: &[StoredJob]) -> Result<Vec<JobReading>, EngineError> {
        let mut readings: Vec<JobReading> = jobs.iter().map(|_| JobReading::default()).collect();
        // A lookup only uses inputs before it.
        for (id, input) in self.rule.inputs_with_ids() {
            check_cancelled(self.cancelled)?;
            match &input.role {
                InputRole::Anchor => {
                    for (reading, job) in readings.iter_mut().zip(jobs) {
                        let fact = job.anchor_fact.ok_or_else(|| {
                            EngineError::internal("a job of a rule with an anchor has none")
                        })?;
                        reading.add(Reading::Found(fact));
                    }
                }
                InputRole::Lookup(lookup) => {
                    self.search_one(id, input, lookup, &mut readings)?;
                }
                InputRole::LookupSet(lookup) => {
                    self.search_set(id, input, lookup, &mut readings)?;
                }
            }
        }
        Ok(readings)
    }

    /// Returns the projections of `facts`, which are current, for the inputs that read them.
    pub(crate) fn projections(
        &mut self,
        facts: impl Iterator<Item = (InputId, FactId)>,
    ) -> Result<Projections, EngineError> {
        let mut by_input: HashMap<InputId, Vec<FactId>> = HashMap::new();
        for (input, fact) in facts {
            by_input.entry(input).or_default().push(fact);
        }
        let mut projections = Projections::default();
        for (id, facts) in by_input {
            check_cancelled(self.cancelled)?;
            let input = self.require_input(id)?;
            let projection = self.rule.projection_of(id, input);
            let kind = self.require_kind(input.kind)?;
            let properties = projection.properties(kind);
            let ids: Vec<PropertyId> = properties.iter().map(|(id, _)| *id).collect();
            let facts = unique(facts.into_iter());
            for (fact, values) in self.fingerprints(input.kind, &ids, &facts)? {
                check_count(&values, properties.len())?;
                let values = properties.iter().map(|(_, property)| *property).zip(values);
                projections.0.insert((id, fact), hash_projection(values));
            }
        }
        Ok(projections)
    }

    /// Reads what each of `readings` found for an input. Facts that several jobs read are read once.
    /// Each set is shuffled if there is a seed.
    pub(crate) fn facts(
        &mut self,
        id: InputId,
        readings: &[&JobReading],
        shuffle_seed: Option<u64>,
    ) -> Result<InputFacts, EngineError> {
        let found = || readings.iter().map(|reading| reading.input(id).facts());
        let ids = unique(found().flatten().map(|found| found.fact));
        let kind_id = self.require_input(id)?.kind;
        let facts = self.database.facts_by_id(self.partition, kind_id, &ids)?;
        let row_of: HashMap<FactId, usize> = ids.into_iter().zip(0..).collect();
        let shuffled = shuffle_seed
            .map(|seed| shuffled_places(self.require_kind(kind_id)?, &facts, seed))
            .transpose()?;

        let mut rows = Vec::with_capacity(found().map(<[_]>::len).sum());
        let mut rows_of_jobs = Vec::with_capacity(readings.len());
        for found in found() {
            let start = rows.len();
            for found in found {
                let row = row_of.get(&found.fact);
                rows.push(*row.ok_or_else(|| EngineError::internal("a fact has no row"))?);
            }
            if let Some(places) = &shuffled
                && let Some(rows) = rows.get_mut(start..)
            {
                rows.sort_unstable_by_key(|&row| places.get(row));
            }
            rows_of_jobs.push(start..rows.len());
        }
        Ok(InputFacts {
            facts: Arc::new(facts),
            rows,
            rows_of_jobs,
        })
    }

    /// Says which facts a lookup found when it found several.
    pub(crate) fn describe_several(
        &mut self,
        id: InputId,
        matches: &[StoredMatch],
    ) -> Result<String, EngineError> {
        let input = self.require_input(id)?;
        let kind = self.require_kind(input.kind)?;
        let named: Vec<FactId> = matches
            .iter()
            .take(MAX_NAMED_MATCHES)
            .map(|found| found.fact)
            .collect();
        let facts = self
            .database
            .facts_by_id(self.partition, input.kind, &named)?;
        let mut keys = rows_of(&facts)
            .map(|row| describe_key(kind, row))
            .collect::<Result<Vec<_>, _>>()
            .map_err(EngineError::internal)?;
        let left_out = matches.len().saturating_sub(named.len());
        if left_out > 0 {
            keys.push(format!("and {left_out} more"));
        }
        Ok(format!(
            "The lookup '{}' found {} facts of kind '{}': {}",
            input.name,
            matches.len(),
            kind.name,
            keys.join("; ")
        ))
    }

    pub(crate) fn fingerprints(
        &mut self,
        kind: KindId,
        properties: &[PropertyId],
        facts: &[FactId],
    ) -> Result<HashMap<FactId, Vec<Option<Fingerprint>>>, EngineError> {
        if facts.is_empty() {
            return Ok(HashMap::new());
        }
        let values = self
            .database
            .fingerprints(self.partition, kind, properties, facts)?;
        check_count(&values, facts.len())?;
        Ok(facts.iter().copied().zip(values).collect())
    }

    pub(crate) fn require_input(&self, id: InputId) -> Result<&'a Input, EngineError> {
        self.rule
            .input(id)
            .ok_or_else(|| EngineError::internal(format!("unknown input {}", id.0)))
    }

    fn require_kind(&self, id: KindId) -> Result<&'a Kind, EngineError> {
        self.schema
            .kind(id)
            .ok_or_else(|| EngineError::internal("an input has an unknown kind"))
    }
}

fn describe_key(kind: &Kind, row: BatchRow<'_>) -> Result<String, ValueError> {
    let values = kind
        .key_properties()
        .map(|(id, _)| Ok(describe(value_of(row, id)?)))
        .collect::<Result<Vec<_>, ValueError>>()?;
    Ok(values.join(", "))
}

fn describe(value: Value<'_>) -> String {
    match value {
        Value::Missing => "nothing".to_owned(),
        Value::Integer(value) | Value::Timestamp(Timestamp(value)) => value.to_string(),
        Value::Boolean(value) => value.to_string(),
        Value::Text(text) => text.to_owned(),
        Value::Bytes(bytes) => hex(bytes),
        Value::Hash(hash) => hex(&hash.0),
        Value::Fingerprint(fingerprint) => hex(fingerprint.as_bytes()),
        Value::File { path, .. } => path.to_string(),
    }
}

fn hex(bytes: &[u8]) -> String {
    let digits: Vec<String> = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    digits.concat()
}

/// Returns what to sort the rows of `facts` by to shuffle them. It depends only on the seed and the keys.
fn shuffled_places(
    kind: &Kind,
    facts: &FactBatch,
    seed: u64,
) -> Result<Vec<[u8; 32]>, EngineError> {
    rows_of(facts)
        .map(|row| {
            let mut hasher = Hasher::new();
            hasher.update(&seed.to_le_bytes());
            for value in key_of(kind, row)? {
                // Hashes have a fixed length, so different keys never give the same bytes.
                hasher.update(&Hash::of_bytes(value.as_bytes()).0);
            }
            Ok(hasher.finish().0)
        })
        .collect()
}

/// Returns the current facts of a kind that have one of these keys.
pub(crate) fn find_current<D: Database>(
    database: &mut D,
    place: Place<'_>,
    kind: KindId,
    keys: Vec<Vec<Fingerprint>>,
) -> Result<Vec<StoredMatch>, EngineError> {
    let conditions: Vec<_> = place
        .schema
        .require_kind(kind)?
        .key_properties()
        .map(|(id, _)| (id, Comparison::Equal))
        .collect();
    let searches: Vec<Vec<_>> = keys
        .into_iter()
        .map(|key| key.into_iter().map(Some).collect())
        .collect();
    let found = database.find_matches(place.partition, kind, &conditions, &searches)?;
    check_count(&found, searches.len())?;
    if found.iter().any(|found| found.len() > 1) {
        return Err(EngineError::internal(
            "several current facts have the same key",
        ));
    }
    Ok(found.into_iter().flatten().collect())
}

/// Returns the values without repeating any, in the order in which they first come.
pub(crate) fn unique<T: Clone + Eq + MapKey>(values: impl Iterator<Item = T>) -> Vec<T> {
    let mut seen = HashSet::new();
    values.filter(|value| seen.insert(value.clone())).collect()
}

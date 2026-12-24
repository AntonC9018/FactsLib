//! What jobs would read now: their anchors, and what their lookups find.

use std::collections::{HashMap, HashSet};
use std::hash::Hash as MapKey;
use std::sync::Arc;

use crate::batch::{BatchRow, FactBatch, ValueError};
use crate::database::{Database, Search};
use crate::error::EngineError;
use crate::lookup::{Lookup, SearchedValue, apply_picks};
use crate::projection::hash_projection;
use crate::rules::{Input, InputId, InputRole, Rule};
use crate::runs::{Observation, Observed, StoredJob, StoredMatch};
use crate::save_plan::check_count;
use crate::schema::{FactId, Kind, KindId, PartitionId, PropertyId, Schema};
use crate::validation::{rows_of, value_of};
use crate::value::{Fingerprint, Hash, Timestamp, Value};

/// A failure names at most this many of the facts that a lookup found.
const MAX_NAMED_MATCHES: usize = 10;

/// What the jobs of a chunk read for one input.
#[derive(Debug)]
pub(crate) struct InputFacts {
    pub(crate) facts: Arc<FactBatch>,
    /// The row for each job, or `None` if it found nothing.
    pub(crate) rows: Vec<Option<usize>>,
}

/// What a job would read for one input.
#[derive(Debug, Clone)]
pub(crate) enum Reading {
    /// The lookup searches with a property of an input that found several facts, or was not searched
    /// itself.
    NotSearched,
    Nothing,
    Found(StoredMatch),
    /// At least two. Jobs that search for the same share them.
    Several(Arc<Vec<StoredMatch>>),
}

/// What a job would read.
#[derive(Debug, Default)]
pub(crate) struct JobReading {
    /// One for each input of the rule.
    inputs: Vec<Reading>,
    /// One for each lookup that was searched.
    pub(crate) searches: Vec<Search>,
}

impl JobReading {
    pub(crate) fn inputs(&self) -> impl Iterator<Item = (InputId, &Reading)> {
        (0..=u32::MAX).map(InputId).zip(&self.inputs)
    }

    pub(crate) fn input(&self, id: InputId) -> &Reading {
        self.inputs.get(id.index()).unwrap_or(&Reading::NotSearched)
    }

    /// The facts found, including all of several.
    pub(crate) fn facts(&self) -> impl Iterator<Item = &StoredMatch> {
        self.inputs.iter().flat_map(|reading| match reading {
            Reading::NotSearched | Reading::Nothing => &[][..],
            Reading::Found(found) => std::slice::from_ref(found),
            Reading::Several(matches) => matches.as_slice(),
        })
    }

    /// Whether a lookup finds nothing that blocks the job then.
    pub(crate) fn lacks_required(&self, rule: &Rule) -> bool {
        self.inputs
            .iter()
            .zip(&rule.inputs)
            .any(|(reading, input)| {
                matches!(reading, Reading::Nothing)
                    && input
                        .lookup()
                        .is_some_and(|lookup| lookup.blocked_if_missing)
            })
    }

    /// Returns the first lookup that finds several facts, with these facts.
    pub(crate) fn several(&self) -> Option<(InputId, &[StoredMatch])> {
        self.inputs().find_map(|(input, reading)| match reading {
            Reading::Several(matches) => Some((input, matches.as_slice())),
            Reading::NotSearched | Reading::Nothing | Reading::Found(_) => None,
        })
    }

    /// Returns what an attempt saves that reads this.
    pub(crate) fn observations(
        &self,
        projections: &Projections,
    ) -> Result<Vec<Observation>, EngineError> {
        self.inputs()
            .filter_map(|(input, reading)| {
                let outcome = match reading {
                    Reading::NotSearched => return None,
                    Reading::Nothing => Observed::Nothing,
                    Reading::Several(_) => Observed::Several,
                    Reading::Found(found) => match projections.get(input, found.fact) {
                        Some(projection) => Observed::Found {
                            fact: found.fact,
                            version: found.version,
                            projection,
                        },
                        None => {
                            return Some(Err(EngineError::internal(format!(
                                "fact {} has no projection",
                                found.fact.0
                            ))));
                        }
                    },
                };
                Some(Ok(Observation { input, outcome }))
            })
            .collect()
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
}

impl<'a, D: Database> Reader<'a, D> {
    /// Returns what each of `jobs` would read now.
    pub(crate) fn read(&mut self, jobs: &[StoredJob]) -> Result<Vec<JobReading>, EngineError> {
        let mut readings: Vec<JobReading> = jobs.iter().map(|_| JobReading::default()).collect();
        // A lookup only uses inputs before it.
        for (id, input) in self.rule.inputs_with_ids() {
            match &input.role {
                InputRole::Anchor => {
                    for (reading, job) in readings.iter_mut().zip(jobs) {
                        let fact = job.anchor_fact.ok_or_else(|| {
                            EngineError::internal("a job of a rule with an anchor has none")
                        })?;
                        reading.inputs.push(Reading::Found(fact));
                    }
                }
                InputRole::Lookup(lookup) => self.search(id, input.kind, lookup, &mut readings)?,
            }
        }
        Ok(readings)
    }

    /// Adds what a lookup finds to each of `readings`.
    fn search(
        &mut self,
        id: InputId,
        kind: KindId,
        lookup: &Lookup,
        readings: &mut [JobReading],
    ) -> Result<(), EngineError> {
        let values = self.searched_values(lookup, readings)?;
        // Many jobs can search for the same.
        let searches = unique(values.iter().filter_map(|values| {
            let values = values.as_ref()?;
            values.iter().copied().collect::<Option<Vec<_>>>()
        }));
        let found = self.find(kind, lookup, &searches)?;
        for (reading, values) in readings.iter_mut().zip(values) {
            let Some(values) = values else {
                reading.inputs.push(Reading::NotSearched);
                continue;
            };
            let complete: Option<Vec<Fingerprint>> = values.iter().copied().collect();
            reading.inputs.push(match complete {
                None => Reading::Nothing,
                Some(complete) => found
                    .get(&complete)
                    .cloned()
                    .ok_or_else(|| EngineError::internal("a search has no outcome"))?,
            });
            reading.searches.push(Search { input: id, values });
        }
        Ok(())
    }

    /// Returns the values that each job searches with, or `None` where it cannot search.
    fn searched_values(
        &mut self,
        lookup: &Lookup,
        readings: &[JobReading],
    ) -> Result<Vec<Option<Vec<Option<Fingerprint>>>>, EngineError> {
        let mut values: Vec<Option<Vec<Option<Fingerprint>>>> =
            vec![Some(Vec::with_capacity(lookup.conditions.len())); readings.len()];
        for condition in &lookup.conditions {
            let (source, property) = match condition.equals {
                SearchedValue::Constant(value) => {
                    for values in values.iter_mut().flatten() {
                        values.push(Some(value));
                    }
                    continue;
                }
                SearchedValue::Input(source, property) => (source, property),
            };
            let facts = unique(
                readings
                    .iter()
                    .filter_map(|reading| match reading.input(source) {
                        Reading::Found(found) => Some(found.fact),
                        Reading::NotSearched | Reading::Nothing | Reading::Several(_) => None,
                    }),
            );
            let kind = self.require_input(source)?.kind;
            let fingerprints = self.fingerprints(kind, &[property], &facts)?;
            for (values, reading) in values.iter_mut().zip(readings) {
                let value = match reading.input(source) {
                    Reading::NotSearched | Reading::Several(_) => {
                        *values = None;
                        continue;
                    }
                    Reading::Nothing => None,
                    Reading::Found(found) => fingerprints
                        .get(&found.fact)
                        .and_then(|values| values.first().copied().flatten()),
                };
                if let Some(values) = values {
                    values.push(value);
                }
            }
        }
        Ok(values)
    }

    fn find(
        &mut self,
        kind: KindId,
        lookup: &Lookup,
        searches: &[Vec<Fingerprint>],
    ) -> Result<HashMap<Vec<Fingerprint>, Reading>, EngineError> {
        if searches.is_empty() {
            return Ok(HashMap::new());
        }
        let properties: Vec<PropertyId> = lookup
            .conditions
            .iter()
            .map(|condition| condition.property)
            .collect();
        let found = self
            .database
            .find_matches(self.partition, kind, &properties, searches)?;
        check_count(&found, searches.len())?;
        searches
            .iter()
            .zip(found)
            .map(|(search, matches)| Ok((search.clone(), self.decide(kind, lookup, matches)?)))
            .collect()
    }

    fn decide(
        &mut self,
        kind: KindId,
        lookup: &Lookup,
        mut matches: Vec<StoredMatch>,
    ) -> Result<Reading, EngineError> {
        if matches.len() > 1 && !lookup.picks.is_empty() {
            let properties: Vec<PropertyId> =
                lookup.picks.iter().map(|pick| pick.property).collect();
            let facts: Vec<FactId> = matches.iter().map(|found| found.fact).collect();
            let values = self
                .database
                .fingerprints(self.partition, kind, &properties, &facts)?;
            check_count(&values, facts.len())?;
            matches = apply_picks(&lookup.picks, &values)
                .into_iter()
                .filter_map(|index| matches.get(index).copied())
                .collect();
        }
        Ok(match *matches {
            [] => Reading::Nothing,
            [found] => Reading::Found(found),
            _ => Reading::Several(Arc::new(matches)),
        })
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
    pub(crate) fn facts(
        &mut self,
        id: InputId,
        readings: &[&JobReading],
    ) -> Result<InputFacts, EngineError> {
        let found: Vec<Option<FactId>> = readings
            .iter()
            .map(|reading| match reading.input(id) {
                Reading::Found(found) => Some(found.fact),
                Reading::NotSearched | Reading::Nothing | Reading::Several(_) => None,
            })
            .collect();
        let ids = unique(found.iter().copied().flatten());
        let kind = self.require_input(id)?.kind;
        let facts = self.database.facts_by_id(self.partition, kind, &ids)?;
        let row_of: HashMap<FactId, usize> = ids.into_iter().zip(0..).collect();
        Ok(InputFacts {
            facts: Arc::new(facts),
            rows: found
                .into_iter()
                .map(|fact| fact.and_then(|fact| row_of.get(&fact).copied()))
                .collect(),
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

    fn fingerprints(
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

    fn require_input(&self, id: InputId) -> Result<&'a Input, EngineError> {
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
        Value::File { path, .. } => path.to_owned(),
    }
}

fn hex(bytes: &[u8]) -> String {
    let digits: Vec<String> = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    digits.concat()
}

/// Returns the values without repeating any, in the order in which they first come.
pub(crate) fn unique<T: Clone + Eq + MapKey>(values: impl Iterator<Item = T>) -> Vec<T> {
    let mut seen = HashSet::new();
    values.filter(|value| seen.insert(value.clone())).collect()
}

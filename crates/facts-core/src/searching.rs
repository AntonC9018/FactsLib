//! What the lookups of jobs find.

use std::collections::HashMap;
use std::sync::Arc;

use crate::database::{Database, Search};
use crate::engine::check_cancelled;
use crate::error::EngineError;
use crate::job_queries::Detail;
use crate::lookup::{Comparison, Condition, Lookup, Match, SearchedValue, SetLookup, apply_picks};
use crate::matching::{Candidate, Group, OfSet, among, found_by_all, sorted};
use crate::reading::{JobReading, Reader, Reading, unique};
use crate::rules::{Input, InputId, InputRole};
use crate::runs::StoredMatch;
use crate::save_plan::check_count;
use crate::schema::{FactId, KindId, PropertyId};
use crate::value::Fingerprint;

/// The value that each condition of a search compares with. `None` is null.
type Values = Vec<Option<Fingerprint>>;

/// What was found for each different search.
type Found<T> = HashMap<Values, T>;

/// What one job searches with in the conditions of a lookup.
#[derive(Debug, Clone, Default)]
struct Searched {
    values: Values,
    /// An earlier fact does not exist or does not meet a null check.
    finds_nothing: bool,
}

/// A property of the one fact that a job reads for an earlier input.
#[derive(Debug, Clone, Copy)]
enum EarlierValue {
    /// The input found several facts, or was not searched.
    Undecided,
    NoFact,
    /// `None` is null.
    Value(Option<Fingerprint>),
}

/// What a match finds for the facts of its set, for all jobs. The database only searches by `==`. Many
/// facts can share those values, so a search by `!=` too would find nearly the same facts for each.
#[derive(Debug)]
struct SearchedMatch<'a> {
    matched: &'a Match,
    set_kind: KindId,
    /// The [`Match::set_properties`] of the facts in the set.
    values: HashMap<FactId, Values>,
    /// The facts that have the values compared with `==`.
    found: Found<Vec<Candidate>>,
}

/// What a match does with one fact of its set.
#[derive(Debug)]
struct SetFact {
    /// What finds the facts that may belong to it, or `None` if nothing can.
    search: Option<Values>,
    compared: OfSet,
}

impl<D: Database> Reader<'_, D> {
    /// Adds what the lookup of `input` finds to each of `readings`.
    pub(crate) fn search_one(
        &mut self,
        id: InputId,
        input: &Input,
        lookup: &Lookup,
        readings: &mut [JobReading],
    ) -> Result<(), EngineError> {
        let searched = self.searched(&input.role, readings)?;
        let found = self
            .find(input.kind, &lookup.conditions, &searched)?
            .into_iter()
            .map(|(values, facts)| Ok((values, self.decide(input.kind, lookup, facts)?)))
            .collect::<Result<Found<_>, EngineError>>()?;
        for (reading, searched) in readings.iter_mut().zip(searched) {
            let now = reading_of(searched.as_ref(), &found)?;
            if lookup.blocked_if_missing && matches!(now, Reading::Nothing) {
                reading.add_missing(id, Vec::new());
            }
            add_search(reading, id, searched, now);
        }
        Ok(())
    }

    /// Adds what the set of `input` finds to each of `readings`.
    pub(crate) fn search_set(
        &mut self,
        id: InputId,
        input: &Input,
        lookup: &SetLookup,
        readings: &mut [JobReading],
    ) -> Result<(), EngineError> {
        let mut searched = self.searched(&input.role, readings)?;
        for (searched, reading) in searched.iter_mut().zip(&*readings) {
            let lacks_set = lookup
                .matches
                .iter()
                .any(|matched| matches!(reading.input(matched.set), Reading::NotSearched));
            if lacks_set {
                *searched = None;
            }
        }

        if lookup.matches.is_empty() {
            let found: Found<_> = self
                .find(input.kind, &lookup.conditions, &searched)?
                .into_iter()
                .map(|(values, facts)| (values, Reading::of_set(sorted(facts))))
                .collect();
            for (reading, searched) in readings.iter_mut().zip(searched) {
                let now = reading_of(searched.as_ref(), &found)?;
                if lookup.blocked_if_empty && matches!(now, Reading::Nothing) {
                    reading.add_missing(id, Vec::new());
                }
                add_search(reading, id, searched, now);
            }
            return Ok(());
        }

        let matches = lookup
            .matches
            .iter()
            .map(|matched| self.search_match(input.kind, lookup, matched, &searched, readings))
            .collect::<Result<Vec<_>, _>>()?;
        for (reading, searched) in readings.iter_mut().zip(searched) {
            check_cancelled(self.cancelled)?;
            let now = match &searched {
                None => Reading::NotSearched,
                Some(searched) => {
                    let found = matches
                        .iter()
                        .map(|matched| matched.found_for(searched, reading))
                        .collect::<Result<Vec<_>, _>>()?;
                    let facts = found_by_all(&found);
                    let is_unmatched = matches
                        .iter()
                        .zip(&found)
                        .any(|(searched, found)| searched.matched.blocks.blocks(found, &facts));
                    if is_unmatched || (lookup.blocked_if_empty && facts.is_empty()) {
                        let mut without_match = Vec::new();
                        // Searching again for each fact of the set is slow, and only a query shows them.
                        let to_list = match self.detail {
                            Detail::Summary => &[],
                            Detail::Full => matches.as_slice(),
                        };
                        for matched in to_list {
                            without_match.extend(matched.without_match(searched, reading, &facts)?);
                        }
                        reading.add_missing(id, without_match);
                    }
                    Reading::of_set(facts)
                }
            };
            add_search(reading, id, searched, now);
        }
        Ok(())
    }

    /// Searches for what may belong to the facts that the jobs read for the set of `matched`. The facts
    /// found also meet the conditions of `lookup`, but maybe not its other matches.
    fn search_match<'m>(
        &mut self,
        kind: KindId,
        lookup: &SetLookup,
        matched: &'m Match,
        searched: &[Option<Searched>],
        readings: &[JobReading],
    ) -> Result<SearchedMatch<'m>, EngineError> {
        let facts_of = |reading: &JobReading| -> Vec<FactId> {
            let facts = reading.input(matched.set).facts();
            facts.iter().map(|found| found.fact).collect()
        };
        let set_kind = self.require_input(matched.set)?.kind;
        let properties: Vec<PropertyId> = matched.set_properties().collect();
        let facts = unique(readings.iter().flat_map(facts_of));
        let mut searched_match = SearchedMatch {
            matched,
            set_kind,
            values: self.fingerprints(set_kind, &properties, &facts)?,
            found: HashMap::new(),
        };

        let mut to_find = Vec::new();
        for (searched, reading) in searched.iter().zip(readings) {
            let Some(searched) = searched else {
                continue;
            };
            for fact in facts_of(reading) {
                to_find.extend(searched_match.read(searched, fact)?.search);
            }
        }
        let conditions: Vec<_> = compared(&lookup.conditions)
            .chain(
                matched
                    .properties_compared_by(Comparison::Equal)
                    .map(|property| (property, Comparison::Equal)),
            )
            .collect();
        let found = self.find_matches(kind, &conditions, unique(to_find.into_iter()))?;
        searched_match.found = self.candidates(kind, matched, found)?;
        Ok(searched_match)
    }

    /// Reads what `matched` compares by `!=` from the facts that were found by `==`.
    fn candidates(
        &mut self,
        kind: KindId,
        matched: &Match,
        found: Found<Vec<StoredMatch>>,
    ) -> Result<Found<Vec<Candidate>>, EngineError> {
        let properties: Vec<PropertyId> = matched
            .properties_compared_by(Comparison::NotEqual)
            .collect();
        let facts = unique(found.values().flatten().map(|found| found.fact));
        let values = if properties.is_empty() {
            HashMap::new()
        } else {
            self.fingerprints(kind, &properties, &facts)?
        };
        let to_candidate = |found: StoredMatch| {
            let must_differ = if properties.is_empty() {
                Vec::new()
            } else {
                let values = values.get(&found.fact).cloned();
                values.ok_or_else(|| EngineError::internal("a fact that was found was not read"))?
            };
            Ok(Candidate { found, must_differ })
        };
        found
            .into_iter()
            .map(|(search, facts)| {
                let candidates = facts.into_iter().map(to_candidate);
                Ok((search, candidates.collect::<Result<_, EngineError>>()?))
            })
            .collect()
    }

    /// Returns what each job searches with, or `None` where an earlier input found several facts
    /// instead of one, or was not searched itself.
    fn searched(
        &mut self,
        role: &InputRole,
        readings: &[JobReading],
    ) -> Result<Vec<Option<Searched>>, EngineError> {
        let mut searched = vec![Some(Searched::default()); readings.len()];
        for condition in role.conditions() {
            let values = match condition.value {
                SearchedValue::Constant(value) => vec![EarlierValue::Value(value); readings.len()],
                SearchedValue::Input(source, property) => {
                    self.earlier_values(source, property, readings)?
                }
            };
            for (searched, value) in searched.iter_mut().zip(values) {
                let Some(current) = searched else {
                    continue;
                };
                match value {
                    EarlierValue::Undecided => *searched = None,
                    EarlierValue::NoFact => {
                        current.finds_nothing = true;
                        current.values.push(None);
                    }
                    EarlierValue::Value(value) => current.values.push(value),
                }
            }
        }
        for (source, check) in role.null_checks() {
            let values = self.earlier_values(*source, check.property, readings)?;
            for (searched, value) in searched.iter_mut().zip(values) {
                let Some(current) = searched else {
                    continue;
                };
                match value {
                    EarlierValue::Undecided => *searched = None,
                    EarlierValue::NoFact => current.finds_nothing = true,
                    EarlierValue::Value(value) => current.finds_nothing |= !check.is_met_by(value),
                }
            }
        }
        Ok(searched)
    }

    /// Returns a property of the one fact that each job reads for `source`.
    fn earlier_values(
        &mut self,
        source: InputId,
        property: PropertyId,
        readings: &[JobReading],
    ) -> Result<Vec<EarlierValue>, EngineError> {
        let kind = self.require_input(source)?.kind;
        let facts = readings
            .iter()
            .flat_map(|reading| reading.input(source).facts());
        let facts = unique(facts.map(|found| found.fact));
        let values = self.fingerprints(kind, &[property], &facts)?;
        readings
            .iter()
            .map(|reading| match reading.input(source) {
                Reading::NotSearched | Reading::Several(_) => Ok(EarlierValue::Undecided),
                Reading::Nothing => Ok(EarlierValue::NoFact),
                Reading::Found(found) => values
                    .get(&found.fact)
                    .and_then(|values| values.first())
                    .map(|value| EarlierValue::Value(*value))
                    .ok_or_else(|| EngineError::internal("an earlier fact was not read")),
                Reading::Set(_) => Err(EngineError::internal("a condition compares with a set")),
            })
            .collect()
    }

    /// Finds the facts that meet `conditions`, for each different search.
    fn find(
        &mut self,
        kind: KindId,
        conditions: &[Condition],
        searched: &[Option<Searched>],
    ) -> Result<Found<Vec<StoredMatch>>, EngineError> {
        let to_find = searched
            .iter()
            .flatten()
            .filter(|searched| !searched.finds_nothing)
            .map(|searched| searched.values.clone());
        let conditions: Vec<_> = compared(conditions).collect();
        self.find_matches(kind, &conditions, unique(to_find))
    }

    fn find_matches(
        &mut self,
        kind: KindId,
        conditions: &[(PropertyId, Comparison)],
        searches: Vec<Values>,
    ) -> Result<Found<Vec<StoredMatch>>, EngineError> {
        if searches.is_empty() {
            return Ok(HashMap::new());
        }
        let found = self
            .database
            .find_matches(self.partition, kind, conditions, &searches)?;
        check_count(&found, searches.len())?;
        Ok(searches.into_iter().zip(found).collect())
    }

    /// Returns what a job reads when a lookup finds these facts.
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
}

impl SearchedMatch<'_> {
    /// Returns what a job must search with for this fact of the set.
    fn read(&self, searched: &Searched, fact: FactId) -> Result<SetFact, EngineError> {
        let (compared, checked) = self
            .values
            .get(&fact)
            .and_then(|values| values.split_at_checked(self.matched.conditions.len()))
            .ok_or_else(|| EngineError::internal("a fact of a set was not read"))?;
        let compared_by = |comparison| {
            let conditions = self.matched.conditions.iter().zip(compared);
            conditions
                .filter(move |(condition, _)| condition.comparison == comparison)
                .map(|(_, value)| *value)
        };
        let mut checks = self.matched.null_checks.iter().zip(checked);
        let finds_nothing =
            searched.finds_nothing || !checks.all(|(check, value)| check.is_met_by(*value));
        let search = || {
            let values = searched.values.iter().copied();
            values.chain(compared_by(Comparison::Equal)).collect()
        };
        Ok(SetFact {
            search: (!finds_nothing).then(search),
            compared: OfSet {
                has_null: compared.contains(&None),
                must_differ: compared_by(Comparison::NotEqual).collect(),
            },
        })
    }

    /// Returns the facts of the set that block a job which gets `read`.
    fn without_match(
        &self,
        searched: &Searched,
        reading: &JobReading,
        read: &[StoredMatch],
    ) -> Result<Vec<(KindId, FactId)>, EngineError> {
        let mut without_match = Vec::new();
        for of_set in reading.input(self.matched.set).facts() {
            let SetFact { search, compared } = self.read(searched, of_set.fact)?;
            let candidates = self.candidates(search.as_ref())?;
            let candidates = among(candidates, read);
            if self.matched.blocks.blocks_for(&compared, &candidates) {
                without_match.push((self.set_kind, of_set.fact));
            }
        }
        Ok(without_match)
    }

    /// Returns what may belong to the facts of the set that search with these values.
    fn candidates(&self, search: Option<&Values>) -> Result<&[Candidate], EngineError> {
        match search {
            Some(search) => Ok(self.found.get(search).ok_or_else(no_outcome)?),
            None => Ok(&[]),
        }
    }

    /// Returns what the match finds for the facts that a job reads in the set. Facts that search with the
    /// same values share a group.
    fn found_for(
        &self,
        searched: &Searched,
        reading: &JobReading,
    ) -> Result<Vec<Group<'_>>, EngineError> {
        let mut groups: HashMap<Option<Values>, Group<'_>> = HashMap::new();
        for of_set in reading.input(self.matched.set).facts() {
            let SetFact { search, compared } = self.read(searched, of_set.fact)?;
            let candidates = self.candidates(search.as_ref())?;
            let group = groups
                .entry(search)
                .or_insert_with(|| Group::of(candidates));
            group.of_set.insert(compared);
        }
        Ok(groups.into_values().collect())
    }
}

fn compared(conditions: &[Condition]) -> impl Iterator<Item = (PropertyId, Comparison)> {
    conditions.iter().map(|it| (it.property, it.comparison))
}

/// Returns what a job reads that searched for this.
fn reading_of(searched: Option<&Searched>, found: &Found<Reading>) -> Result<Reading, EngineError> {
    match searched {
        None => Ok(Reading::NotSearched),
        Some(searched) if searched.finds_nothing => Ok(Reading::Nothing),
        Some(searched) => found.get(&searched.values).cloned().ok_or_else(no_outcome),
    }
}

/// Adds what a job reads for the lookup `id`, and what it searched for.
fn add_search(reading: &mut JobReading, id: InputId, searched: Option<Searched>, now: Reading) {
    reading.add(now);
    reading.searches.extend(searched.map(|searched| Search {
        input: id,
        values: searched.values,
    }));
}

fn no_outcome() -> EngineError {
    EngineError::internal("a search has no outcome")
}

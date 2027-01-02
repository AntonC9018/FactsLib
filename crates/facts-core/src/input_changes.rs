//! How what two attempts read, or an attempt and a job now, differs.

use std::collections::{BTreeMap, HashSet};

use crate::error::EngineError;
use crate::rows::{RowPosition, ToRead};
use crate::rules::{InputId, Rule};
use crate::runs::{Observation, Observed};
use crate::schema::{FactId, VersionId};
use crate::value::Hash;

/// A fact that a job read before and now, if something that the job depends on differs. A lookup that finds
/// several facts where there should be one reads none. So a job whose lookup found nothing and now finds
/// several has changed inputs, but no such fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputChange {
    pub input: InputId,
    /// `None` if the fact appeared.
    pub before: Option<RowPosition>,
    /// `None` if the fact is gone.
    pub after: Option<RowPosition>,
}

/// An [`InputChange`] whose facts were not read yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct VersionChange {
    input: u32,
    before: Option<VersionId>,
    after: Option<VersionId>,
}

impl VersionChange {
    /// Adds the facts to `facts`. `rule` is the one that read them.
    pub(crate) fn resolve(
        self,
        rule: &Rule,
        facts: &mut ToRead<VersionId>,
    ) -> Result<InputChange, EngineError> {
        let input = InputId(self.input);
        let kind = rule
            .input(input)
            .ok_or_else(|| EngineError::internal("a change is of an unknown input"))?
            .kind;
        let mut add = |version: Option<VersionId>| version.map(|version| facts.add(kind, version));
        Ok(InputChange {
            input,
            before: add(self.before),
            after: add(self.after),
        })
    }
}

/// The version of a fact that was read before and the one read now, with their projections.
type Versions = [Option<(VersionId, Hash)>; 2];

/// Returns the facts that differ, by their inputs and ids. Several facts found where there should be one
/// count as none, because the job does not get them.
pub(crate) fn changes_between(before: &[Observation], after: &[Observation]) -> Vec<VersionChange> {
    let mut read: BTreeMap<(u32, i64), Versions> = BTreeMap::new();
    for (place, observations) in [before, after].into_iter().enumerate() {
        for observation in observations {
            let Observed::Found {
                fact,
                version,
                projection,
            } = observation.outcome
            else {
                continue;
            };
            let versions = read.entry((observation.input.0, fact.0)).or_default();
            if let Some(read) = versions.get_mut(place) {
                *read = Some((version, projection));
            }
        }
    }
    read.into_iter()
        .filter(|(_, [before, after])| before.map(|it| it.1) != after.map(|it| it.1))
        .map(|((input, _), [before, after])| VersionChange {
            input,
            before: before.map(|it| it.0),
            after: after.map(|it| it.0),
        })
        .collect()
}

/// Whether the two differ in something that a job depends on.
pub(crate) fn have_changed(before: &[Observation], after: &[Observation]) -> bool {
    #[derive(PartialEq, Eq, Hash)]
    enum Read {
        Nothing,
        Fact(FactId, Hash),
        Several,
    }
    let read = |observations: &[Observation]| -> HashSet<(InputId, Read)> {
        let read = observations.iter().map(|observation| {
            let read = match observation.outcome {
                Observed::Nothing => Read::Nothing,
                Observed::Found {
                    fact, projection, ..
                } => Read::Fact(fact, projection),
                Observed::Several => Read::Several,
            };
            (observation.input, read)
        });
        read.collect()
    };
    read(before) != read(after)
}

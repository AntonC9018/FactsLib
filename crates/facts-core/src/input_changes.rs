//! How what two attempts read, or an attempt and a job now, differs.

use std::collections::{BTreeMap, BTreeSet, HashSet};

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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VersionChange {
    input: InputId,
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
        let kind = rule
            .input(self.input)
            .ok_or_else(|| EngineError::internal("a change is of an unknown input"))?
            .kind;
        let mut add = |version: Option<VersionId>| version.map(|version| facts.add(kind, version));
        Ok(InputChange {
            input: self.input,
            before: add(self.before),
            after: add(self.after),
        })
    }
}

/// A version of a fact, and the hash of what a job depends on in it.
#[derive(Debug, Clone, Copy)]
struct ReadVersion {
    version: VersionId,
    projection: Hash,
}

/// The facts that a job got, by their inputs and ids. Several facts found where there should be one count
/// as none, because the job does not get them.
fn facts_read(observations: &[Observation]) -> BTreeMap<(InputId, FactId), ReadVersion> {
    let facts = observations
        .iter()
        .filter_map(|observation| match observation.outcome {
            Observed::Found {
                fact,
                version,
                projection,
            } => Some((
                (observation.input, fact),
                ReadVersion {
                    version,
                    projection,
                },
            )),
            Observed::Nothing | Observed::Several => None,
        });
    facts.collect()
}

/// Returns the facts that differ, by their inputs and ids.
pub(crate) fn changes_between(before: &[Observation], after: &[Observation]) -> Vec<VersionChange> {
    let before = facts_read(before);
    let after = facts_read(after);
    let facts: BTreeSet<_> = before.keys().chain(after.keys()).collect();
    facts
        .into_iter()
        .filter_map(|fact| {
            let (before, after) = (before.get(fact), after.get(fact));
            let is_same = before.map(|it| it.projection) == after.map(|it| it.projection);
            (!is_same).then(|| VersionChange {
                input: fact.0,
                before: before.map(|it| it.version),
                after: after.map(|it| it.version),
            })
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

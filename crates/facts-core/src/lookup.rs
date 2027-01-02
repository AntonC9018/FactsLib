//! Lookups: how the jobs of a rule search for facts, and which of several matches they find.

use crate::blocking::BlockingJobs;
use crate::rules::InputId;
use crate::schema::{
    DeclarationError, Keep, Kind, Property, PropertyId, PropertyRole, PropertyType,
};
use crate::validation::can_equal;
use crate::value::Fingerprint;

/// How a job searches for the one fact of an input.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lookup {
    /// The fact must meet all of them.
    pub conditions: Vec<Condition>,
    /// If the fact of an earlier input does not meet one, the lookup finds nothing.
    pub null_checks: Vec<(InputId, NullCheck)>,
    /// Each chooses among the facts that tie in those before it. Without any, several matches fail the
    /// job.
    pub picks: Vec<Pick>,
    /// Whether the job is blocked while there is no match. Otherwise it runs without the fact. It is no
    /// part of what must match the saved declarations, because it does not change what a job reads.
    pub blocked_if_missing: bool,
    /// Which other jobs block the job because of what this lookup may find, besides those that the run
    /// asks for. It is no part of what must match the saved declarations either.
    pub blocked_by: BlockingJobs,
}

/// How a job searches for all facts of an input. A fact must meet all conditions and all matches.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetLookup {
    pub conditions: Vec<Condition>,
    /// If the fact of an earlier input does not meet one, the set is empty.
    pub null_checks: Vec<(InputId, NullCheck)>,
    pub matches: Vec<Match>,
    /// Like [`Match::blocks`], it is no part of what must match the saved declarations.
    pub blocked_if_empty: bool,
    /// Like [`Lookup::blocked_by`].
    pub blocked_by: BlockingJobs,
}

/// How a condition compares two values. Null equals only null.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Comparison {
    Equal,
    NotEqual,
}

/// Compares a property of the searched fact with a value. Null equals only null.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Condition {
    pub property: PropertyId,
    pub comparison: Comparison,
    pub value: SearchedValue,
}

/// What a [`Condition`] compares with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchedValue {
    /// `None` is null.
    Constant(Option<Fingerprint>),
    /// A property of the fact that the job reads for an earlier input. If there is no such fact, the
    /// lookup finds nothing.
    Input(InputId, PropertyId),
}

/// Requires that a property of an earlier fact is null, or that it is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NullCheck {
    pub property: PropertyId,
    pub is_null: bool,
}

/// The searched fact must belong to a fact of an earlier set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub set: InputId,
    /// One fact of the set must meet all of them. There is at least one.
    pub conditions: Vec<MatchCondition>,
    /// Checks on the fact of the set.
    pub null_checks: Vec<NullCheck>,
    pub blocks: MatchBlocks,
}

/// Compares a property of the searched fact with one of a fact in the set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchCondition {
    pub property: PropertyId,
    pub comparison: Comparison,
    pub set_property: PropertyId,
}

/// When a match blocks a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchBlocks {
    Never,
    /// A fact of the set has no match in what the job reads, and none of its compared properties is
    /// null.
    IfUnmatched,
    /// A fact of the set has no match in what the job reads, or one of its compared properties is null.
    IfNullOrUnmatched,
}

/// Chooses the facts with the greatest or the least value of an integer or timestamp property. A
/// missing value loses to any other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pick {
    pub order: PickOrder,
    pub property: PropertyId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickOrder {
    Min,
    Max,
}

impl Lookup {
    pub(crate) fn finds_same_as(&self, other: &Self) -> bool {
        self.conditions == other.conditions
            && self.null_checks == other.null_checks
            && self.picks == other.picks
    }
}

impl SetLookup {
    pub(crate) fn finds_same_as(&self, other: &Self) -> bool {
        self.conditions == other.conditions
            && self.null_checks == other.null_checks
            && self.matches.len() == other.matches.len()
            && self
                .matches
                .iter()
                .zip(&other.matches)
                .all(|(matched, other)| matched.finds_same_as(other))
    }

    pub(crate) fn blocks_jobs(&self) -> bool {
        self.blocked_if_empty
            || self
                .matches
                .iter()
                .any(|matched| matched.blocks != MatchBlocks::Never)
    }

    /// Whether jobs can be blocked because `set`, which a match uses, is empty. The facts of the other
    /// sets are then unmatched.
    pub(crate) fn blocks_jobs_without(&self, set: InputId) -> bool {
        self.blocked_if_empty
            || self
                .matches
                .iter()
                .any(|matched| matched.blocks != MatchBlocks::Never && matched.set != set)
    }
}

impl Match {
    fn finds_same_as(&self, other: &Self) -> bool {
        self.set == other.set
            && self.conditions == other.conditions
            && self.null_checks == other.null_checks
    }

    /// Returns the properties of the searched fact that are compared this way.
    pub(crate) fn properties_compared_by(
        &self,
        comparison: Comparison,
    ) -> impl Iterator<Item = PropertyId> {
        self.conditions
            .iter()
            .filter(move |condition| condition.comparison == comparison)
            .map(|condition| condition.property)
    }

    /// Returns the properties of the facts in the set that decide what is found.
    pub(crate) fn set_properties(&self) -> impl Iterator<Item = PropertyId> {
        let compared = self.conditions.iter().map(|it| it.set_property);
        compared.chain(self.null_checks.iter().map(|it| it.property))
    }

    pub(crate) fn check(&self, kind: &Kind, set_kind: &Kind) -> Result<(), DeclarationError> {
        if self.conditions.is_empty() {
            return Err(DeclarationError::new(format!(
                "a match must compare at least one property of kind '{}'",
                kind.name
            )));
        }
        for condition in &self.conditions {
            check_comparable(
                (kind, condition.property),
                (set_kind, condition.set_property),
            )?;
        }
        for check in &self.null_checks {
            check.check(set_kind)?;
        }
        Ok(())
    }
}

impl NullCheck {
    pub(crate) fn check(self, kind: &Kind) -> Result<(), DeclarationError> {
        require_nullable(kind, self.property)
    }

    pub(crate) fn is_met_by(self, value: Option<Fingerprint>) -> bool {
        value.is_none() == self.is_null
    }
}

impl Condition {
    pub(crate) fn check_constant(
        &self,
        kind: &Kind,
        value: Option<Fingerprint>,
    ) -> Result<(), DeclarationError> {
        let Some(value) = value else {
            return require_nullable(kind, self.property);
        };
        let property = require_property(kind, self.property)?;
        if !can_equal(property, value) {
            return Err(DeclarationError::new(format!(
                "a value of {} bytes can never equal property '{}' of kind '{}'",
                value.as_bytes().len(),
                property.name,
                kind.name
            )));
        }
        Ok(())
    }
}

/// Checks that a property of the searched fact can be compared with one of an earlier fact.
pub(crate) fn check_comparable(
    (kind, id): (&Kind, PropertyId),
    (source_kind, source_id): (&Kind, PropertyId),
) -> Result<(), DeclarationError> {
    let property = require_property(kind, id)?;
    let source = require_property(source_kind, source_id)?;
    let is_private = |property: &Property| property.keep == Keep::Hash;
    let problem = if property.property_type != source.property_type {
        "have different types"
    } else if is_private(property) != is_private(source) {
        "must both be private, or neither"
    } else {
        return Ok(());
    };
    Err(DeclarationError::new(format!(
        "property '{}' of kind '{}' cannot be compared with property '{}' of kind '{}': they \
         {problem}",
        property.name, kind.name, source.name, source_kind.name
    )))
}

impl Pick {
    pub(crate) fn check(self, kind: &Kind) -> Result<(), DeclarationError> {
        let property = require_property(kind, self.property)?;
        if !matches!(
            property.property_type,
            PropertyType::Integer | PropertyType::Timestamp
        ) {
            return Err(DeclarationError::new(format!(
                "a lookup cannot pick by property '{}' of kind '{}': it is no integer or timestamp",
                property.name, kind.name
            )));
        }
        Ok(())
    }
}

fn require_property(kind: &Kind, id: PropertyId) -> Result<&Property, DeclarationError> {
    kind.property(id).ok_or_else(|| {
        DeclarationError::new(format!("kind '{}' has no property {}", kind.name, id.0))
    })
}

fn require_nullable(kind: &Kind, id: PropertyId) -> Result<(), DeclarationError> {
    let property = require_property(kind, id)?;
    if property.role != PropertyRole::Optional {
        return Err(DeclarationError::new(format!(
            "property '{}' of kind '{}' cannot be compared with null: it always has a value",
            property.name, kind.name
        )));
    }
    Ok(())
}

/// Returns the positions of the matches that the picks leave. `matches` has the values of the picked
/// properties of each match, in the order of `picks`.
pub(crate) fn apply_picks(picks: &[Pick], matches: &[Vec<Option<Fingerprint>>]) -> Vec<usize> {
    let mut left: Vec<usize> = (0..matches.len()).collect();
    for (position, pick) in picks.iter().enumerate() {
        let value_of = |index: usize| {
            matches
                .get(index)
                .and_then(|values| values.get(position).copied().flatten())
                .and_then(number_in)
        };
        let values = left.iter().filter_map(|&index| value_of(index));
        let best = match pick.order {
            PickOrder::Min => values.min(),
            PickOrder::Max => values.max(),
        };
        // If the value is missing in all of them, they tie.
        left.retain(|&index| value_of(index) == best);
    }
    left
}

/// Returns the integer or timestamp that a fingerprint is of.
fn number_in(fingerprint: Fingerprint) -> Option<i64> {
    fingerprint
        .as_bytes()
        .try_into()
        .ok()
        .map(i64::from_le_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Value;

    fn left(orders: &[PickOrder], matches: &[&[Option<i64>]]) -> Vec<usize> {
        let picks: Vec<Pick> = (0..)
            .zip(orders)
            .map(|(id, &order)| Pick {
                order,
                property: PropertyId(id),
            })
            .collect();
        let matches: Vec<Vec<_>> = matches
            .iter()
            .map(|values| {
                values
                    .iter()
                    .map(|value| value.and_then(|value| Fingerprint::of(Value::Integer(value))))
                    .collect()
            })
            .collect();
        apply_picks(&picks, &matches)
    }

    #[test]
    fn each_pick_chooses_among_the_ties_of_those_before_it() {
        use PickOrder::{Max, Min};
        let matches: &[&[Option<i64>]] = &[
            &[Some(-300), Some(1)],
            &[Some(5), Some(9)],
            &[Some(5), Some(2)],
            &[None, Some(0)],
        ];
        assert_eq!(left(&[], matches), [0, 1, 2, 3]);
        assert_eq!(left(&[Max], matches), [1, 2]);
        assert_eq!(left(&[Min], matches), [0]);
        assert_eq!(left(&[Max, Min], matches), [2]);
        assert_eq!(left(&[Max, Max], matches), [1]);
    }

    #[test]
    fn missing_values_lose_and_tie_with_each_other() {
        use PickOrder::{Max, Min};
        for order in [Max, Min] {
            assert_eq!(left(&[order], &[&[None], &[Some(i64::MIN)]]), [1]);
            assert_eq!(left(&[order], &[&[None], &[Some(i64::MAX)]]), [1]);
            assert_eq!(left(&[order], &[&[None], &[None]]), [0, 1]);
        }
        assert_eq!(left(&[Max], &[]), Vec::<usize>::new());
    }
}

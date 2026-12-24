//! Lookups: how the jobs of a rule search for a fact, and which of several matches they find.

use crate::rules::InputId;
use crate::schema::{DeclarationError, Keep, Kind, Property, PropertyId, PropertyType};
use crate::validation::can_equal;
use crate::value::Fingerprint;

/// How a job searches for the one fact of an input.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lookup {
    /// The fact must meet all of them.
    pub conditions: Vec<Condition>,
    /// Each chooses among the facts that tie in those before it. Without any, several matches fail the
    /// job.
    pub picks: Vec<Pick>,
    /// Whether the job is blocked while there is no match. Otherwise it runs without the fact. It is no
    /// part of what must match the saved declarations, because it does not change what a job reads.
    pub blocked_if_missing: bool,
}

/// A property of the searched fact must equal a value. A missing value equals nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Condition {
    pub property: PropertyId,
    pub equals: SearchedValue,
}

/// What a [`Condition`] compares with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchedValue {
    Constant(Fingerprint),
    /// A property of the fact that the job reads for an earlier input.
    Input(InputId, PropertyId),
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
        self.conditions == other.conditions && self.picks == other.picks
    }

    /// Returns the properties of earlier inputs that the conditions use.
    pub(crate) fn sources(&self) -> impl Iterator<Item = (PropertyId, InputId)> {
        self.conditions
            .iter()
            .filter_map(|condition| match condition.equals {
                SearchedValue::Constant(_) => None,
                SearchedValue::Input(input, property) => Some((property, input)),
            })
    }

    /// Returns the properties of `input` that the conditions use.
    pub(crate) fn properties_used_of(&self, input: InputId) -> impl Iterator<Item = PropertyId> {
        self.sources()
            .filter(move |(_, source)| *source == input)
            .map(|(property, _)| property)
    }

    /// Returns the properties of the searched fact that are compared, without repeating any.
    #[must_use]
    pub fn searched_properties(&self) -> Vec<PropertyId> {
        let mut properties: Vec<PropertyId> = self
            .conditions
            .iter()
            .map(|condition| condition.property)
            .collect();
        properties.sort_unstable_by_key(|id| id.0);
        properties.dedup();
        properties
    }
}

impl Condition {
    pub(crate) fn check_constant(
        &self,
        kind: &Kind,
        value: Fingerprint,
    ) -> Result<(), DeclarationError> {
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

    /// Checks a condition that compares with the property `source` of an earlier input.
    pub(crate) fn check_source(
        &self,
        kind: &Kind,
        source_kind: &Kind,
        source: PropertyId,
    ) -> Result<(), DeclarationError> {
        let property = require_property(kind, self.property)?;
        let source = require_property(source_kind, source)?;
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

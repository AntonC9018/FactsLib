//! What a job depends on in a fact that it reads.

use crate::schema::{DeclarationError, Kind, Property, PropertyId, properties_with_ids};
use crate::value::{Fingerprint, Hash, Hasher};

const PROJECTION_TAG: &[u8] = b"facts-projection-v1\0";

/// The part of a fact whose changes make the jobs that read it run again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Projection {
    WholeFact,
    /// At least one, in the declared order of the kind.
    Properties(Vec<PropertyId>),
    /// Only whether there is a fact.
    Existence,
}

impl Projection {
    pub(crate) fn of_properties(
        kind: &Kind,
        properties: &[PropertyId],
    ) -> Result<Self, DeclarationError> {
        if properties.is_empty() {
            return Err(DeclarationError::new(
                "at least one property must be given for what invalidates an input",
            ));
        }
        let mut sorted = properties.to_vec();
        sorted.sort_unstable_by_key(|id| id.0);
        for (index, id) in sorted.iter().enumerate() {
            let property = kind.property(*id).ok_or_else(|| {
                DeclarationError::new(format!("kind '{}' has no property {}", kind.name, id.0))
            })?;
            if sorted.get(index.saturating_add(1)) == Some(id) {
                return Err(DeclarationError::new(format!(
                    "property '{}' is given twice for what invalidates an input",
                    property.name
                )));
            }
        }
        Ok(Self::Properties(sorted))
    }

    /// Returns this projection with `more` properties.
    pub(crate) fn with(&self, more: impl Iterator<Item = PropertyId>) -> Self {
        let mut properties: Vec<PropertyId> = match self {
            Self::WholeFact => return Self::WholeFact,
            Self::Properties(properties) => properties.clone(),
            Self::Existence => Vec::new(),
        };
        properties.extend(more);
        if properties.is_empty() {
            return Self::Existence;
        }
        properties.sort_unstable_by_key(|id| id.0);
        properties.dedup();
        Self::Properties(properties)
    }

    /// Returns the properties that count, in the order that [`hash_projection`] expects.
    #[must_use]
    pub fn properties<'a>(&self, kind: &'a Kind) -> Vec<(PropertyId, &'a Property)> {
        let mut properties: Vec<_> = properties_with_ids(&kind.properties)
            .filter(|(id, _)| match self {
                Self::WholeFact => true,
                Self::Properties(ids) => ids.contains(id),
                Self::Existence => false,
            })
            .collect();
        properties.sort_unstable_by_key(|(_, property)| property.name.as_str());
        properties
    }
}

/// Hashes the values of [`Projection::properties`]. Properties are told apart by their names, and
/// missing values are left out. So the hash stays the same when the kind gets another property, or
/// has them in another order.
#[must_use]
pub fn hash_projection<'a>(
    values: impl IntoIterator<Item = (&'a Property, Option<Fingerprint>)>,
) -> Hash {
    let mut hasher = Hasher::new();
    hasher.update(PROJECTION_TAG);
    for (property, fingerprint) in values {
        if let Some(fingerprint) = fingerprint {
            // Hashes have a fixed length, so nothing else needs one to tell the parts apart.
            hasher.update(&Hash::of_bytes(property.name.as_bytes()).0);
            hasher.update(&Hash::of_bytes(fingerprint.as_bytes()).0);
        }
    }
    hasher.finish()
}

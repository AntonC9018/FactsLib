//! Translation between the declared schema and a saved one that has the same declarations in
//! another order.

use std::sync::Arc;

use crate::batch::{FactBatch, RowKind};
use crate::changes::{Action, ChangeSet, Operation};
use crate::database::{Filter, Page};
use crate::error::EngineError;
use crate::schema::{Kind, KindId, Property, PropertyId, Schema, properties_with_ids};
use crate::validation::{fact_kind_of, rows_of};
use crate::value::Fingerprint;

/// How a saved schema relates to the declared one.
#[derive(Debug)]
pub(crate) enum SchemaMatch {
    Same,
    Reordered(SchemaMapping),
    Different,
}

/// Where each declaration is in the saved schema.
#[derive(Debug)]
pub(crate) struct SchemaMapping {
    saved_schema: Arc<Schema>,
    partition_properties: Vec<PropertyPair>,
    /// In the order of the declared kinds.
    kinds: Vec<KindMapping>,
}

#[derive(Debug)]
struct KindMapping {
    saved_kind: KindId,
    /// In the order of the declared properties.
    properties: Vec<PropertyPair>,
}

/// The ids of one property in the two schemas.
#[derive(Debug, Clone, Copy)]
struct PropertyPair {
    declared: PropertyId,
    saved: PropertyId,
}

pub(crate) fn match_schemas(declared: &Schema, saved: &Schema) -> SchemaMatch {
    if declared == saved {
        return SchemaMatch::Same;
    }
    match map_schema(declared, saved) {
        Some(mapping) => SchemaMatch::Reordered(mapping),
        None => SchemaMatch::Different,
    }
}

// Names are unique within a schema. So if the counts are equal and each declaration has its equal
// in the saved schema, nothing is left over there.
fn map_schema(declared: &Schema, saved: &Schema) -> Option<SchemaMapping> {
    let same_folders = declared.input_folders().len() == saved.input_folders().len()
        && declared
            .input_folders()
            .iter()
            .all(|folder| saved.has_input_folder(folder));
    if !same_folders || declared.kinds().len() != saved.kinds().len() {
        return None;
    }
    Some(SchemaMapping {
        saved_schema: Arc::new(saved.clone()),
        partition_properties: map_properties(
            declared.partition_properties(),
            saved.partition_properties(),
        )?,
        kinds: declared
            .kinds()
            .iter()
            .map(|kind| map_kind(kind, saved))
            .collect::<Option<_>>()?,
    })
}

fn map_kind(declared: &Kind, saved: &Schema) -> Option<KindMapping> {
    let saved_kind = saved.kind_id(&declared.name)?;
    Some(KindMapping {
        saved_kind,
        properties: map_properties(&declared.properties, &saved.kind(saved_kind)?.properties)?,
    })
}

fn map_properties(declared: &[Property], saved: &[Property]) -> Option<Vec<PropertyPair>> {
    if declared.len() != saved.len() {
        return None;
    }
    properties_with_ids(declared)
        .map(|(declared_id, property)| {
            let (saved_id, _) = properties_with_ids(saved).find(|(_, other)| *other == property)?;
            Some(PropertyPair {
                declared: declared_id,
                saved: saved_id,
            })
        })
        .collect()
}

impl SchemaMapping {
    pub(crate) fn saved_kind(&self, declared: KindId) -> Result<KindId, EngineError> {
        Ok(self.kind(declared)?.saved_kind)
    }

    /// Puts the values of a declared partition key in the order of the saved schema.
    pub(crate) fn saved_partition_key(
        &self,
        key: &[Fingerprint],
    ) -> Result<Vec<Fingerprint>, EngineError> {
        let mut pairs = self.partition_properties.clone();
        pairs.sort_by_key(|pair| pair.saved.index());
        pairs
            .iter()
            .map(|pair| {
                key.get(pair.declared.index())
                    .copied()
                    .ok_or_else(|| EngineError::internal("partition key has too few values"))
            })
            .collect()
    }

    /// Translates changes on the declared schema.
    pub(crate) fn saved_changes(&self, changes: &ChangeSet) -> Result<ChangeSet, EngineError> {
        let mut saved = ChangeSet::new(&self.saved_schema);
        for row in rows_of(&changes.rows) {
            let (declared_kind, _) = fact_kind_of(row).map_err(EngineError::internal)?;
            let kind = self.kind(declared_kind)?;
            saved
                .rows
                .add_copy(
                    RowKind::Kind(kind.saved_kind),
                    row,
                    to_saved(&kind.properties),
                )
                .map_err(EngineError::internal)?;
        }
        for operation in &changes.operations {
            let action = match operation.action {
                Action::Rescan(kind) => Action::Rescan(self.saved_kind(kind)?),
                Action::Record | Action::Retract => operation.action,
            };
            saved.operations.push(Operation {
                action,
                ..operation.clone()
            });
        }
        Ok(saved)
    }

    pub(crate) fn saved_filter(
        &self,
        kind: KindId,
        filter: &Filter,
    ) -> Result<Filter, EngineError> {
        match filter {
            Filter::Equals(property, value) => {
                let pair = self
                    .kind(kind)?
                    .properties
                    .get(property.index())
                    .ok_or_else(|| EngineError::internal("filter property has no mapping"))?;
                Ok(Filter::Equals(pair.saved, *value))
            }
            Filter::And(left, right) => Ok(Filter::And(
                Box::new(self.saved_filter(kind, left)?),
                Box::new(self.saved_filter(kind, right)?),
            )),
            Filter::Or(left, right) => Ok(Filter::Or(
                Box::new(self.saved_filter(kind, left)?),
                Box::new(self.saved_filter(kind, right)?),
            )),
        }
    }

    /// Translates a page of the saved kind to the declared `kind`.
    pub(crate) fn declared_page(
        &self,
        declared_schema: &Arc<Schema>,
        kind: KindId,
        page: &Page,
    ) -> Result<Page, EngineError> {
        let mapping = self.kind(kind)?;
        let mut facts = FactBatch::new(declared_schema);
        for row in rows_of(&page.facts) {
            if page.facts.row_kind(row.row) != Some(RowKind::Kind(mapping.saved_kind)) {
                return Err(EngineError::internal(
                    "current_page returned a row of another kind",
                ));
            }
            let to_declared = mapping
                .properties
                .iter()
                .map(|pair| (pair.saved, pair.declared));
            facts
                .add_copy(RowKind::Kind(kind), row, to_declared)
                .map_err(EngineError::internal)?;
        }
        Ok(Page {
            facts,
            next_after: page.next_after,
        })
    }

    fn kind(&self, declared: KindId) -> Result<&KindMapping, EngineError> {
        self.kinds
            .get(declared.index())
            .ok_or_else(|| EngineError::internal("kind has no mapping"))
    }
}

fn to_saved(pairs: &[PropertyPair]) -> impl Iterator<Item = (PropertyId, PropertyId)> {
    pairs.iter().map(|pair| (pair.declared, pair.saved))
}

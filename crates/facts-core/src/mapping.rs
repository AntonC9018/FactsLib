//! Translation between the declared schema and a saved one that has the same declarations in
//! another order.

use crate::batch::{BatchRow, FactBatch, RowKind};
use crate::changes::{Action, Operation};
use crate::database::{Filter, Page};
use crate::error::EngineError;
use crate::schema::{Kind, KindId, Property, PropertyId, Schema, properties_with_ids};
use crate::validation::{fact_kind_of, rows_of, value_of};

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
    saved_schema: Schema,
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
        saved_schema: saved.clone(),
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
    pub(crate) fn saved_schema(&self) -> &Schema {
        &self.saved_schema
    }

    pub(crate) fn saved_kind(&self, declared: KindId) -> Result<KindId, EngineError> {
        Ok(self.kind(declared)?.saved_kind)
    }

    pub(crate) fn saved_partition_key(&self, key: &FactBatch) -> Result<FactBatch, EngineError> {
        let mut saved = FactBatch::new(&self.saved_schema);
        copy_row(
            BatchRow { batch: key, row: 0 },
            &mut saved,
            RowKind::PartitionKey,
            to_saved(&self.partition_properties),
        )?;
        Ok(saved)
    }

    /// Translates operations on the declared schema.
    pub(crate) fn saved_operations(
        &self,
        declared_schema: &Schema,
        operations: &[Operation],
    ) -> Result<Vec<Operation>, EngineError> {
        operations
            .iter()
            .map(|operation| {
                let action = match operation.action {
                    Action::Rescan(kind) => Action::Rescan(self.saved_kind(kind)?),
                    Action::Record | Action::Retract => operation.action,
                };
                let mut rows = FactBatch::new(&self.saved_schema);
                for row in rows_of(&operation.rows) {
                    let (declared_kind, _) =
                        fact_kind_of(declared_schema, row).map_err(EngineError::internal)?;
                    let kind = self.kind(declared_kind)?;
                    copy_row(
                        row,
                        &mut rows,
                        RowKind::Kind(kind.saved_kind),
                        to_saved(&kind.properties),
                    )?;
                }
                Ok(Operation {
                    action,
                    rows,
                    note: operation.note.clone(),
                })
            })
            .collect()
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
        declared_schema: &Schema,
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
            copy_row(row, &mut facts, RowKind::Kind(kind), to_declared)?;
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

/// Appends a copy of `source` to `target`. `properties` holds the ids of each property in the
/// source and the target.
fn copy_row(
    source: BatchRow<'_>,
    target: &mut FactBatch,
    target_kind: RowKind,
    properties: impl Iterator<Item = (PropertyId, PropertyId)>,
) -> Result<(), EngineError> {
    target.add(target_kind).map_err(EngineError::internal)?;
    for (from, to) in properties {
        let value = value_of(source, from).map_err(EngineError::internal)?;
        target.set(to, value).map_err(EngineError::internal)?;
    }
    Ok(())
}

//! Engine orchestration and pure decision logic.

use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::batch::{BatchRow, FactBatch, RowKind, ValueError};
use crate::changes::{ChangeCounts, ChangeOp, ChangeSet, property_id_from_index};
use crate::database::{
    Database, DatabaseError, Filter, NewVersion, Page, PartitionMode, StoredContent, StoredFact,
    StoredValue, VersionContent,
};
use crate::schema::{
    DeclarationError, FactId, Kind, KindId, PartitionId, PropertyId, PropertyRole, PropertyType,
    Schema, VersionId,
};
use crate::value::{Fingerprint, Timestamp, Value};

/// An error returned by [`Engine`] operations.
#[derive(Debug)]
pub enum EngineError {
    Declaration(DeclarationError),
    Value(ValueError),
    NeedsMigration,
    MigrationRefused,
    PartitionNotFound,
    PartitionExists,
    Cancelled,
    Database(DatabaseError),
    Internal(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Declaration(err) => fmt::Display::fmt(err, f),
            Self::Value(err) => fmt::Display::fmt(err, f),
            Self::NeedsMigration => f.write_str("database needs migration"),
            Self::MigrationRefused => {
                f.write_str("migration refused: saved schema differs from requested schema")
            }
            Self::PartitionNotFound => f.write_str("partition not found"),
            Self::PartitionExists => f.write_str("partition already exists"),
            Self::Cancelled => f.write_str("operation was cancelled"),
            Self::Database(err) => fmt::Display::fmt(err, f),
            Self::Internal(message) => write!(f, "internal error: {message}"),
        }
    }
}

impl Error for EngineError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Declaration(err) => Some(err),
            Self::Value(err) => Some(err),
            Self::Database(err) => Some(err),
            Self::NeedsMigration
            | Self::MigrationRefused
            | Self::PartitionNotFound
            | Self::PartitionExists
            | Self::Cancelled
            | Self::Internal(_) => None,
        }
    }
}

impl From<DeclarationError> for EngineError {
    fn from(error: DeclarationError) -> Self {
        Self::Declaration(error)
    }
}

impl From<ValueError> for EngineError {
    fn from(error: ValueError) -> Self {
        Self::Value(error)
    }
}

impl From<DatabaseError> for EngineError {
    fn from(error: DatabaseError) -> Self {
        match error {
            DatabaseError::Cancelled => Self::Cancelled,
            DatabaseError::Busy | DatabaseError::Failed { .. } | DatabaseError::Damaged { .. } => {
                Self::Database(error)
            }
        }
    }
}

/// Coordinates schema checks, partitions, reads, and transactional saves.
#[derive(Debug)]
pub struct Engine<D> {
    database: D,
    schema: Schema,
    mapping: SchemaMapping,
    needs_migration: bool,
}

impl<D: Database> Engine<D> {
    /// Opens an engine over `database` for `schema`, checking whether migration is needed.
    pub fn open(mut database: D, schema: Schema) -> Result<Self, EngineError> {
        schema.validate_keys_present()?;
        let saved = database.read_schema()?;
        let (mapping, needs_migration) = match saved.as_ref() {
            Some(saved_schema) => match SchemaMapping::build(&schema, saved_schema)? {
                Some(mapping) => (mapping, false),
                None => (SchemaMapping::identity(), true),
            },
            None => (SchemaMapping::identity(), true),
        };
        Ok(Self {
            database,
            schema,
            mapping,
            needs_migration,
        })
    }

    /// Returns the schema this engine was opened with.
    #[must_use]
    pub fn schema(&self) -> &Schema {
        &self.schema
    }

    /// Returns `true` when the database has no schema or a different schema.
    #[must_use]
    pub fn needs_migration(&self) -> bool {
        self.needs_migration
    }

    /// Creates tables for an empty database, or refuses if a different schema is already saved.
    pub fn migrate(&mut self) -> Result<(), EngineError> {
        if !self.needs_migration {
            return Ok(());
        }
        self.database.begin()?;
        let result = (|| -> Result<SchemaMapping, EngineError> {
            if let Some(saved) = self.database.read_schema()? {
                if let Some(mapping) = SchemaMapping::build(&self.schema, &saved)? {
                    self.database.commit()?;
                    return Ok(mapping);
                }
                return Err(EngineError::MigrationRefused);
            }
            self.database.create_tables(&self.schema)?;
            self.database.commit()?;
            Ok(SchemaMapping::identity())
        })();
        match result {
            Ok(mapping) => {
                self.mapping = mapping;
                self.needs_migration = false;
                Ok(())
            }
            Err(err) => {
                roll_back(&mut self.database);
                Err(err)
            }
        }
    }

    /// Opens, creates, or opens-or-creates a partition matching `key`.
    pub fn open_partition(
        &mut self,
        key: &FactBatch,
        mode: PartitionMode,
    ) -> Result<PartitionId, EngineError> {
        self.require_migrated()?;
        validate_partition_key(&self.schema, key)?;
        let translated = self.mapping.translate_partition_key(key)?;
        let db_key = translated.as_ref().unwrap_or(key);
        match mode {
            PartitionMode::Open => self
                .database
                .find_partition(db_key)?
                .ok_or(EngineError::PartitionNotFound),
            PartitionMode::Create => self.create_partition(db_key),
            PartitionMode::OpenOrCreate => {
                if let Some(existing) = self.database.find_partition(db_key)? {
                    return Ok(existing);
                }
                self.open_or_create_in_tx(db_key)
            }
        }
    }

    /// Reads one page of current facts for `kind` in `partition`.
    pub fn current_page(
        &mut self,
        partition: PartitionId,
        kind: KindId,
        filter: Option<&Filter>,
        after: Option<FactId>,
        max_rows: u32,
        cancelled: &AtomicBool,
    ) -> Result<Page, EngineError> {
        self.require_migrated()?;
        check_cancelled(cancelled)?;
        let kind_schema = self.schema.kind(kind).ok_or_else(|| {
            EngineError::Value(ValueError::new(format!("unknown kind id: {}", kind.0)))
        })?;
        if max_rows == 0 {
            return Err(EngineError::Value(ValueError::new(
                "max_rows must be greater than zero",
            )));
        }
        if let Some(filter_expr) = filter {
            validate_filter(kind_schema, filter_expr)?;
        }
        let saved_kind = self.mapping.saved_kind(kind)?;
        let translated_filter = match filter {
            Some(filter_expr) => self.mapping.translate_filter(kind, filter_expr)?,
            None => None,
        };
        let db_filter = translated_filter.as_ref().or(filter);
        let page = self
            .database
            .current_page(partition, saved_kind, db_filter, after, max_rows, cancelled)?;
        self.mapping.translate_page(&self.schema, kind, page)
    }

    /// Applies `changes` to `partition` in a single transaction.
    pub fn save(
        &mut self,
        partition: PartitionId,
        changes: &ChangeSet,
        recorded_at: Timestamp,
        cancelled: &AtomicBool,
    ) -> Result<ChangeCounts, EngineError> {
        self.require_migrated()?;
        check_cancelled(cancelled)?;
        if changes.schema() != &self.schema {
            return Err(EngineError::Value(ValueError::new(
                "change set schema does not match engine schema",
            )));
        }

        let per_kind = collect_desired_by_kind(&self.schema, changes.ops())?;
        let touched_kinds = sorted_touched_kinds(&per_kind)?;
        if touched_kinds.is_empty() {
            return Ok(ChangeCounts::default());
        }

        self.database.begin()?;
        let result = self.save_in_tx(partition, &per_kind, &touched_kinds, recorded_at, cancelled);
        if result.is_err() {
            roll_back(&mut self.database);
        }
        result
    }

    fn require_migrated(&self) -> Result<(), EngineError> {
        if self.needs_migration {
            return Err(EngineError::NeedsMigration);
        }
        Ok(())
    }

    fn create_partition(&mut self, key: &FactBatch) -> Result<PartitionId, EngineError> {
        self.database.begin()?;
        let result = (|| -> Result<PartitionId, EngineError> {
            if self.database.find_partition(key)?.is_some() {
                return Err(EngineError::PartitionExists);
            }
            let id = PartitionId(self.database.take_ids(1)?);
            self.database.insert_partition(id, key)?;
            self.database.commit()?;
            Ok(id)
        })();
        if result.is_err() {
            roll_back(&mut self.database);
        }
        result
    }

    fn open_or_create_in_tx(&mut self, key: &FactBatch) -> Result<PartitionId, EngineError> {
        self.database.begin()?;
        let result = (|| -> Result<PartitionId, EngineError> {
            if let Some(existing) = self.database.find_partition(key)? {
                self.database.commit()?;
                return Ok(existing);
            }
            let id = PartitionId(self.database.take_ids(1)?);
            self.database.insert_partition(id, key)?;
            self.database.commit()?;
            Ok(id)
        })();
        if result.is_err() {
            roll_back(&mut self.database);
        }
        result
    }

    fn save_in_tx(
        &mut self,
        partition: PartitionId,
        per_kind: &[KindPlan<'_>],
        touched_kinds: &[usize],
        recorded_at: Timestamp,
        cancelled: &AtomicBool,
    ) -> Result<ChangeCounts, EngineError> {
        let mut counts = ChangeCounts::default();
        let mut kind_writes: Vec<(KindId, Vec<PlannedWrite<'_>>)> = Vec::new();
        let mut version_count: usize = 0;

        for &kind_index in touched_kinds {
            let plan = per_kind
                .get(kind_index)
                .ok_or_else(|| EngineError::Internal("kind index out of bounds".to_owned()))?;
            let kind_schema = self.schema.kinds().get(kind_index).ok_or_else(|| {
                EngineError::Internal("schema kind index out of bounds".to_owned())
            })?;
            let kind_id = u32::try_from(kind_index)
                .map(KindId)
                .map_err(|err| EngineError::Internal(format!("kind index exceeds u32: {err}")))?;
            let saved_kind = self.mapping.saved_kind(kind_id)?;

            let writes = if let Some(rescan_note) = plan.rescan_note {
                let raw_stored = self.database.facts_of_kind(partition, saved_kind)?;
                let stored = self.mapping.translate_stored_facts(kind_id, raw_stored)?;
                plan_rescan(kind_schema, &stored, plan, rescan_note, &mut counts)?
            } else {
                let key_batch = build_key_batch(
                    &self.schema,
                    &self.mapping,
                    kind_id,
                    kind_schema,
                    &plan.entries,
                )?;
                let key_rows: Vec<BatchRow<'_>> = (0..key_batch.len())
                    .map(|row| BatchRow {
                        batch: &key_batch,
                        row,
                    })
                    .collect();
                let raw_stored = self
                    .database
                    .facts_by_key(partition, saved_kind, &key_rows)?;
                let stored = self
                    .mapping
                    .translate_opt_stored_facts(kind_id, raw_stored)?;
                plan_targeted(kind_schema, &stored, plan, &mut counts)?
            };

            version_count = version_count
                .checked_add(writes.len())
                .ok_or_else(|| EngineError::Internal("version count overflow".to_owned()))?;

            if !writes.is_empty() {
                kind_writes.push((kind_id, writes));
            }
        }

        let mut next_id = if version_count > 0 {
            let count_u32 = u32::try_from(version_count).map_err(|err| {
                EngineError::Internal(format!("id allocation count exceeds u32: {err}"))
            })?;
            Some(self.database.take_ids(count_u32)?)
        } else {
            None
        };

        for (kind_id, writes) in kind_writes {
            write_kind_versions(
                &mut self.database,
                &self.mapping,
                partition,
                kind_id,
                writes,
                &mut next_id,
                recorded_at,
            )?;
        }

        check_cancelled(cancelled)?;
        self.database.commit()?;
        Ok(counts)
    }
}

fn write_kind_versions<D: Database>(
    database: &mut D,
    mapping: &SchemaMapping,
    partition: PartitionId,
    kind_id: KindId,
    writes: Vec<PlannedWrite<'_>>,
    next_id: &mut Option<i64>,
    recorded_at: Timestamp,
) -> Result<(), EngineError> {
    let saved_kind = mapping.saved_kind(kind_id)?;
    if let Some(saved_schema) = mapping.saved_schema.as_ref() {
        let kind_map = mapping.kind_mapping(kind_id)?;
        if saved_schema.kind(saved_kind).is_none() {
            return Err(EngineError::Internal("saved kind missing".to_owned()));
        }
        let mut saved_batch = FactBatch::new(saved_schema);
        let mut meta_writes: Vec<(VersionId, FactId, Option<usize>, &str)> =
            Vec::with_capacity(writes.len());
        for write in writes {
            let version_raw = take_next_id(next_id)?;
            let fact = write.fact.unwrap_or(FactId(version_raw));
            let version = VersionId(version_raw);
            let row_slot = match write.content {
                VersionContent::Values(row) => {
                    let saved_row_index = saved_batch.len();
                    append_translated_row(&mut saved_batch, saved_kind, kind_map, row)?;
                    Some(saved_row_index)
                }
                VersionContent::Retraction => None,
            };
            meta_writes.push((version, fact, row_slot, write.note));
        }
        let versions: Vec<NewVersion<'_>> = meta_writes
            .into_iter()
            .map(|(version, fact, row_slot, note)| NewVersion {
                version,
                fact,
                content: match row_slot {
                    Some(row) => VersionContent::Values(BatchRow {
                        batch: &saved_batch,
                        row,
                    }),
                    None => VersionContent::Retraction,
                },
                note,
                recorded_at,
            })
            .collect();
        database.insert_versions(partition, saved_kind, &versions)?;
        return Ok(());
    }

    let mut versions = Vec::with_capacity(writes.len());
    for write in writes {
        let version_raw = take_next_id(next_id)?;
        let fact = write.fact.unwrap_or(FactId(version_raw));
        let version = VersionId(version_raw);
        versions.push(NewVersion {
            version,
            fact,
            content: write.content,
            note: write.note,
            recorded_at,
        });
    }
    database.insert_versions(partition, kind_id, &versions)?;
    Ok(())
}

#[derive(Debug, Clone)]
struct KindMapping {
    saved_kind: KindId,
    decl_to_saved: Vec<PropertyId>,
    saved_to_decl: Vec<PropertyId>,
    decl_key_to_saved_key: Vec<usize>,
}

#[derive(Debug, Clone)]
struct SchemaMapping {
    saved_schema: Option<Schema>,
    partition_decl_to_saved: Vec<usize>,
    kinds: Vec<KindMapping>,
}

impl SchemaMapping {
    fn identity() -> Self {
        Self {
            saved_schema: None,
            partition_decl_to_saved: Vec::new(),
            kinds: Vec::new(),
        }
    }

    fn build(declared: &Schema, saved: &Schema) -> Result<Option<Self>, EngineError> {
        if declared.input_folders().len() != saved.input_folders().len() {
            return Ok(None);
        }
        for folder in declared.input_folders() {
            if !saved.has_input_folder(folder) {
                return Ok(None);
            }
        }

        if declared.partition_properties().len() != saved.partition_properties().len() {
            return Ok(None);
        }
        let mut is_identity = true;
        let mut partition_decl_to_saved = Vec::with_capacity(declared.partition_properties().len());
        for (decl_idx, decl_prop) in declared.partition_properties().iter().enumerate() {
            let Some((saved_idx, saved_prop)) = saved
                .partition_properties()
                .iter()
                .enumerate()
                .find(|(_, candidate)| candidate.name == decl_prop.name)
            else {
                return Ok(None);
            };
            if saved_prop != decl_prop {
                return Ok(None);
            }
            if saved_idx != decl_idx {
                is_identity = false;
            }
            partition_decl_to_saved.push(saved_idx);
        }

        if declared.kinds().len() != saved.kinds().len() {
            return Ok(None);
        }
        let mut kinds = Vec::with_capacity(declared.kinds().len());
        for (decl_kind_idx, decl_kind) in declared.kinds().iter().enumerate() {
            let Some((saved_kind_idx, saved_kind)) = saved
                .kinds()
                .iter()
                .enumerate()
                .find(|(_, candidate)| candidate.name == decl_kind.name)
            else {
                return Ok(None);
            };
            if saved_kind_idx != decl_kind_idx {
                is_identity = false;
            }
            let Some((kind_map, kind_is_identity)) =
                build_kind_mapping(decl_kind, saved_kind_idx, saved_kind)?
            else {
                return Ok(None);
            };
            if !kind_is_identity {
                is_identity = false;
            }
            kinds.push(kind_map);
        }

        if is_identity {
            return Ok(Some(Self::identity()));
        }
        Ok(Some(Self {
            saved_schema: Some(saved.clone()),
            partition_decl_to_saved,
            kinds,
        }))
    }

    fn saved_kind(&self, declared: KindId) -> Result<KindId, EngineError> {
        if self.saved_schema.is_none() {
            return Ok(declared);
        }
        Ok(self.kind_mapping(declared)?.saved_kind)
    }

    fn kind_mapping(&self, declared: KindId) -> Result<&KindMapping, EngineError> {
        let index = usize::try_from(declared.0)
            .map_err(|err| EngineError::Internal(format!("kind id exceeds usize: {err}")))?;
        self.kinds
            .get(index)
            .ok_or_else(|| EngineError::Internal("kind mapping missing".to_owned()))
    }

    fn translate_partition_key(&self, key: &FactBatch) -> Result<Option<FactBatch>, EngineError> {
        let Some(saved_schema) = self.saved_schema.as_ref() else {
            return Ok(None);
        };
        let mut saved_key = FactBatch::new(saved_schema);
        saved_key.add(RowKind::PartitionKey);
        for (decl_idx, &saved_idx) in self.partition_decl_to_saved.iter().enumerate() {
            let decl_prop = property_id_from_index(decl_idx)
                .map_err(|err| EngineError::Internal(err.to_string()))?;
            let saved_prop = property_id_from_index(saved_idx)
                .map_err(|err| EngineError::Internal(err.to_string()))?;
            let value = key
                .get(0, decl_prop)
                .ok_or_else(|| EngineError::Internal("missing partition key slot".to_owned()))?;
            saved_key
                .set(saved_prop, value)
                .map_err(|err| EngineError::Internal(err.to_string()))?;
        }
        Ok(Some(saved_key))
    }

    fn translate_filter(
        &self,
        kind: KindId,
        filter: &Filter,
    ) -> Result<Option<Filter>, EngineError> {
        if self.saved_schema.is_none() {
            return Ok(None);
        }
        let kind_map = self.kind_mapping(kind)?;
        Ok(Some(translate_filter_with_map(kind_map, filter)?))
    }

    fn translate_stored_facts(
        &self,
        kind: KindId,
        stored: Vec<StoredFact>,
    ) -> Result<Vec<StoredFact>, EngineError> {
        if self.saved_schema.is_none() {
            return Ok(stored);
        }
        let kind_map = self.kind_mapping(kind)?;
        stored
            .into_iter()
            .map(|fact| translate_stored_fact(kind_map, fact))
            .collect()
    }

    fn translate_opt_stored_facts(
        &self,
        kind: KindId,
        stored: Vec<Option<StoredFact>>,
    ) -> Result<Vec<Option<StoredFact>>, EngineError> {
        if self.saved_schema.is_none() {
            return Ok(stored);
        }
        let kind_map = self.kind_mapping(kind)?;
        stored
            .into_iter()
            .map(|opt| match opt {
                Some(fact) => translate_stored_fact(kind_map, fact).map(Some),
                None => Ok(None),
            })
            .collect()
    }

    fn translate_page(
        &self,
        declared_schema: &Schema,
        decl_kind: KindId,
        page: Page,
    ) -> Result<Page, EngineError> {
        if self.saved_schema.is_none() {
            return Ok(page);
        }
        let kind_map = self.kind_mapping(decl_kind)?;
        let mut decl_facts = FactBatch::new(declared_schema);
        for row in 0..page.facts.len() {
            if page.facts.row_kind(row) != Some(RowKind::Kind(kind_map.saved_kind)) {
                return Err(EngineError::Internal(
                    "current_page returned unexpected row kind".to_owned(),
                ));
            }
            decl_facts.add(RowKind::Kind(decl_kind));
            for (decl_idx, &saved_prop) in kind_map.decl_to_saved.iter().enumerate() {
                let decl_prop = property_id_from_index(decl_idx)
                    .map_err(|err| EngineError::Internal(err.to_string()))?;
                let value = page.facts.get(row, saved_prop).ok_or_else(|| {
                    EngineError::Internal("missing saved property slot".to_owned())
                })?;
                decl_facts
                    .set(decl_prop, value)
                    .map_err(|err| EngineError::Internal(err.to_string()))?;
            }
        }
        Ok(Page {
            facts: decl_facts,
            next_after: page.next_after,
        })
    }
}

fn build_kind_mapping(
    decl_kind: &Kind,
    saved_kind_index: usize,
    saved_kind: &Kind,
) -> Result<Option<(KindMapping, bool)>, EngineError> {
    if decl_kind.properties.len() != saved_kind.properties.len() {
        return Ok(None);
    }
    let saved_kind_id = u32::try_from(saved_kind_index)
        .map(KindId)
        .map_err(|err| EngineError::Internal(format!("kind index exceeds u32: {err}")))?;

    let mut saved_key_ordinal = Vec::with_capacity(saved_kind.properties.len());
    let mut next_saved_key: usize = 0;
    for prop in &saved_kind.properties {
        if prop.role == PropertyRole::Key {
            saved_key_ordinal.push(Some(next_saved_key));
            next_saved_key = next_saved_key
                .checked_add(1)
                .ok_or_else(|| EngineError::Internal("key ordinal overflow".to_owned()))?;
        } else {
            saved_key_ordinal.push(None);
        }
    }

    let mut decl_to_saved = Vec::with_capacity(decl_kind.properties.len());
    let mut saved_to_decl = vec![PropertyId(0); saved_kind.properties.len()];
    let mut decl_key_to_saved_key = Vec::new();
    let mut is_identity = true;

    for (decl_idx, decl_prop) in decl_kind.properties.iter().enumerate() {
        let Some((saved_idx, saved_prop)) = saved_kind
            .properties
            .iter()
            .enumerate()
            .find(|(_, candidate)| candidate.name == decl_prop.name)
        else {
            return Ok(None);
        };
        if saved_prop != decl_prop {
            return Ok(None);
        }
        if saved_idx != decl_idx {
            is_identity = false;
        }
        let decl_prop_id = property_id_from_index(decl_idx)
            .map_err(|err| EngineError::Internal(err.to_string()))?;
        let saved_prop_id = property_id_from_index(saved_idx)
            .map_err(|err| EngineError::Internal(err.to_string()))?;
        decl_to_saved.push(saved_prop_id);
        let slot = saved_to_decl
            .get_mut(saved_idx)
            .ok_or_else(|| EngineError::Internal("saved property index out of range".to_owned()))?;
        *slot = decl_prop_id;
        if decl_prop.role == PropertyRole::Key {
            let ordinal = saved_key_ordinal
                .get(saved_idx)
                .copied()
                .flatten()
                .ok_or_else(|| EngineError::Internal("missing saved key ordinal".to_owned()))?;
            if ordinal != decl_key_to_saved_key.len() {
                is_identity = false;
            }
            decl_key_to_saved_key.push(ordinal);
        }
    }

    Ok(Some((
        KindMapping {
            saved_kind: saved_kind_id,
            decl_to_saved,
            saved_to_decl,
            decl_key_to_saved_key,
        },
        is_identity,
    )))
}

fn translate_filter_with_map(
    kind_map: &KindMapping,
    filter: &Filter,
) -> Result<Filter, EngineError> {
    match filter {
        Filter::Equals(prop_id, fp) => {
            let index = usize::try_from(prop_id.0).map_err(|err| {
                EngineError::Internal(format!("property id exceeds usize: {err}"))
            })?;
            let saved_prop =
                kind_map.decl_to_saved.get(index).copied().ok_or_else(|| {
                    EngineError::Internal("filter property out of range".to_owned())
                })?;
            Ok(Filter::Equals(saved_prop, *fp))
        }
        Filter::And(left, right) => Ok(Filter::And(
            Box::new(translate_filter_with_map(kind_map, left)?),
            Box::new(translate_filter_with_map(kind_map, right)?),
        )),
        Filter::Or(left, right) => Ok(Filter::Or(
            Box::new(translate_filter_with_map(kind_map, left)?),
            Box::new(translate_filter_with_map(kind_map, right)?),
        )),
    }
}

fn translate_stored_fact(
    kind_map: &KindMapping,
    fact: StoredFact,
) -> Result<StoredFact, EngineError> {
    if fact.key.len() != kind_map.decl_key_to_saved_key.len() {
        return Err(EngineError::Internal(
            "stored fact key length does not match schema".to_owned(),
        ));
    }
    let mut decl_key = Vec::with_capacity(kind_map.decl_key_to_saved_key.len());
    for &saved_key_idx in &kind_map.decl_key_to_saved_key {
        let fp = fact
            .key
            .get(saved_key_idx)
            .copied()
            .ok_or_else(|| EngineError::Internal("stored key index out of range".to_owned()))?;
        decl_key.push(fp);
    }

    let content = match fact.content {
        StoredContent::Retracted => StoredContent::Retracted,
        StoredContent::Present(saved_values) => {
            if saved_values.len() != kind_map.decl_to_saved.len() {
                return Err(EngineError::Internal(
                    "stored fact property count does not match schema".to_owned(),
                ));
            }
            let mut decl_values = Vec::with_capacity(kind_map.decl_to_saved.len());
            for &saved_prop in &kind_map.decl_to_saved {
                let saved_idx = usize::try_from(saved_prop.0).map_err(|err| {
                    EngineError::Internal(format!("saved property id exceeds usize: {err}"))
                })?;
                let val = saved_values
                    .get(saved_idx)
                    .ok_or_else(|| {
                        EngineError::Internal("stored property index out of range".to_owned())
                    })?
                    .clone();
                decl_values.push(val);
            }
            StoredContent::Present(decl_values)
        }
    };

    Ok(StoredFact {
        fact: fact.fact,
        key: decl_key,
        content,
    })
}

fn append_translated_row(
    target: &mut FactBatch,
    saved_kind: KindId,
    kind_map: &KindMapping,
    source_row: BatchRow<'_>,
) -> Result<(), EngineError> {
    target.add(RowKind::Kind(saved_kind));
    for (saved_idx, &decl_prop) in kind_map.saved_to_decl.iter().enumerate() {
        let saved_prop = property_id_from_index(saved_idx)
            .map_err(|err| EngineError::Internal(err.to_string()))?;
        let value = source_row
            .batch
            .get(source_row.row, decl_prop)
            .ok_or_else(|| EngineError::Internal("missing source property slot".to_owned()))?;
        target
            .set(saved_prop, value)
            .map_err(|err| EngineError::Internal(err.to_string()))?;
    }
    Ok(())
}

fn take_next_id(next_id: &mut Option<i64>) -> Result<i64, EngineError> {
    let current =
        next_id.ok_or_else(|| EngineError::Internal("exhausted allocated ids".to_owned()))?;
    *next_id = Some(
        current
            .checked_add(1)
            .ok_or_else(|| EngineError::Internal("id space overflow".to_owned()))?,
    );
    Ok(current)
}

fn roll_back<D: Database>(database: &mut D) {
    if database.roll_back().is_err() {
        // Keep the original error rather than masking it with a rollback failure.
    }
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), EngineError> {
    if cancelled.load(Ordering::Acquire) {
        return Err(EngineError::Cancelled);
    }
    Ok(())
}

fn validate_partition_key(schema: &Schema, key: &FactBatch) -> Result<(), EngineError> {
    if key.len() != 1 {
        return Err(EngineError::Value(ValueError::new(
            "partition key batch must contain exactly one row",
        )));
    }
    if key.row_kind(0) != Some(RowKind::PartitionKey) {
        return Err(EngineError::Value(ValueError::new(
            "partition key row must have RowKind::PartitionKey",
        )));
    }
    if !key.partition_key_matches_properties(schema.partition_properties()) {
        return Err(EngineError::Value(ValueError::new(
            "partition key layout does not match schema",
        )));
    }
    for (index, property) in schema.partition_properties().iter().enumerate() {
        let prop_id = property_id_from_index(index)?;
        match key.get(0, prop_id) {
            Some(Value::Missing) | None => {
                return Err(EngineError::Value(ValueError::new(format!(
                    "partition key is missing property '{}'",
                    property.name
                ))));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

fn validate_filter(kind_schema: &Kind, filter: &Filter) -> Result<(), EngineError> {
    match filter {
        Filter::Equals(prop_id, value) => {
            let index = usize::try_from(prop_id.0).ok().ok_or_else(|| {
                EngineError::Value(ValueError::new(format!(
                    "unknown property id: {}",
                    prop_id.0
                )))
            })?;
            let property = kind_schema.properties.get(index).ok_or_else(|| {
                EngineError::Value(ValueError::new(format!(
                    "unknown property id {} on kind '{}'",
                    prop_id.0, kind_schema.name
                )))
            })?;
            if value.is_none() && property.role != PropertyRole::Optional {
                return Err(EngineError::Value(ValueError::new(format!(
                    "filter cannot match missing on non-optional property '{}'",
                    property.name
                ))));
            }
            Ok(())
        }
        Filter::And(left, right) | Filter::Or(left, right) => {
            validate_filter(kind_schema, left)?;
            validate_filter(kind_schema, right)
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum DesiredState<'a> {
    Present { row: BatchRow<'a>, note: &'a str },
    Retracted { row: BatchRow<'a>, note: &'a str },
}

#[derive(Debug)]
struct DesiredEntry<'a> {
    key: Vec<Fingerprint>,
    state: DesiredState<'a>,
}

#[derive(Debug, Default)]
struct KindPlan<'a> {
    rescan_note: Option<&'a str>,
    entries: Vec<DesiredEntry<'a>>,
    index_by_key: HashMap<Vec<Fingerprint>, usize>,
}

impl<'a> KindPlan<'a> {
    fn touched(&self) -> bool {
        self.rescan_note.is_some() || !self.entries.is_empty()
    }

    fn set(&mut self, key: Vec<Fingerprint>, state: DesiredState<'a>) {
        if let Some(&existing_index) = self.index_by_key.get(&key) {
            if let Some(entry) = self.entries.get_mut(existing_index) {
                entry.state = state;
            }
            return;
        }
        let next_index = self.entries.len();
        self.entries.push(DesiredEntry {
            key: key.clone(),
            state,
        });
        self.index_by_key.insert(key, next_index);
    }

    fn clear_entries(&mut self) {
        self.entries.clear();
        self.index_by_key.clear();
    }
}

fn collect_desired_by_kind<'a>(
    schema: &Schema,
    ops: &'a [ChangeOp],
) -> Result<Vec<KindPlan<'a>>, EngineError> {
    let mut plans: Vec<KindPlan<'a>> = (0..schema.kinds().len())
        .map(|_| KindPlan::default())
        .collect();

    for op in ops {
        match op {
            ChangeOp::Record { facts, note } => {
                for row in 0..facts.len() {
                    let kind = match facts.row_kind(row) {
                        Some(RowKind::Kind(kind)) => kind,
                        Some(RowKind::PartitionKey) | None => {
                            return Err(EngineError::Internal(
                                "change set contains invalid fact row kind".to_owned(),
                            ));
                        }
                    };
                    let kind_index = kind_index(schema, kind)?;
                    let kind_schema = schema_kind(schema, kind_index)?;
                    let batch_row = BatchRow { batch: facts, row };
                    let key = extract_key(kind_schema, batch_row)?;
                    let plan = plan_mut(&mut plans, kind_index)?;
                    plan.set(
                        key,
                        DesiredState::Present {
                            row: batch_row,
                            note: note.as_str(),
                        },
                    );
                }
            }
            ChangeOp::Retract { keys, note } => {
                for row in 0..keys.len() {
                    let kind = match keys.row_kind(row) {
                        Some(RowKind::Kind(kind)) => kind,
                        Some(RowKind::PartitionKey) | None => {
                            return Err(EngineError::Internal(
                                "change set contains invalid key row kind".to_owned(),
                            ));
                        }
                    };
                    let kind_index = kind_index(schema, kind)?;
                    let kind_schema = schema_kind(schema, kind_index)?;
                    let batch_row = BatchRow { batch: keys, row };
                    let key = extract_key(kind_schema, batch_row)?;
                    let plan = plan_mut(&mut plans, kind_index)?;
                    plan.set(
                        key,
                        DesiredState::Retracted {
                            row: batch_row,
                            note: note.as_str(),
                        },
                    );
                }
            }
            ChangeOp::Rescan { kind, facts, note } => {
                let kind_index = kind_index(schema, *kind)?;
                let kind_schema = schema_kind(schema, kind_index)?;
                let plan = plan_mut(&mut plans, kind_index)?;
                plan.rescan_note = Some(note.as_str());
                plan.clear_entries();
                for row in 0..facts.len() {
                    let batch_row = BatchRow { batch: facts, row };
                    let key = extract_key(kind_schema, batch_row)?;
                    plan.set(
                        key,
                        DesiredState::Present {
                            row: batch_row,
                            note: note.as_str(),
                        },
                    );
                }
            }
        }
    }

    Ok(plans)
}

fn sorted_touched_kinds(plans: &[KindPlan<'_>]) -> Result<Vec<usize>, EngineError> {
    let mut touched = Vec::new();
    for (index, plan) in plans.iter().enumerate() {
        if plan.touched() {
            let _ = u32::try_from(index)
                .map_err(|err| EngineError::Internal(format!("kind index exceeds u32: {err}")))?;
            touched.push(index);
        }
    }
    Ok(touched)
}

fn kind_index(schema: &Schema, kind: KindId) -> Result<usize, EngineError> {
    let index = usize::try_from(kind.0)
        .map_err(|err| EngineError::Internal(format!("kind id exceeds usize: {err}")))?;
    if index >= schema.kinds().len() {
        return Err(EngineError::Internal("kind id out of range".to_owned()));
    }
    Ok(index)
}

fn schema_kind(schema: &Schema, index: usize) -> Result<&Kind, EngineError> {
    schema
        .kinds()
        .get(index)
        .ok_or_else(|| EngineError::Internal("kind index out of range".to_owned()))
}

fn plan_mut<'a, 'b>(
    plans: &'b mut [KindPlan<'a>],
    index: usize,
) -> Result<&'b mut KindPlan<'a>, EngineError> {
    plans
        .get_mut(index)
        .ok_or_else(|| EngineError::Internal("kind plan index out of range".to_owned()))
}

fn extract_key(
    kind_schema: &Kind,
    batch_row: BatchRow<'_>,
) -> Result<Vec<Fingerprint>, EngineError> {
    let mut key = Vec::new();
    for (index, property) in kind_schema.properties.iter().enumerate() {
        if property.role != PropertyRole::Key {
            continue;
        }
        let prop_id =
            property_id_from_index(index).map_err(|err| EngineError::Internal(err.to_string()))?;
        let value = batch_row
            .batch
            .get(batch_row.row, prop_id)
            .ok_or_else(|| EngineError::Internal("missing key property slot".to_owned()))?;
        let fp = Fingerprint::of(value)
            .ok_or_else(|| EngineError::Internal("missing key property value".to_owned()))?;
        key.push(fp);
    }
    Ok(key)
}

fn build_key_batch(
    declared_schema: &Schema,
    mapping: &SchemaMapping,
    decl_kind: KindId,
    decl_kind_schema: &Kind,
    entries: &[DesiredEntry<'_>],
) -> Result<FactBatch, EngineError> {
    if let Some(saved_schema) = mapping.saved_schema.as_ref() {
        let kind_map = mapping.kind_mapping(decl_kind)?;
        let saved_kind_schema = saved_schema
            .kind(kind_map.saved_kind)
            .ok_or_else(|| EngineError::Internal("saved kind missing".to_owned()))?;
        let mut batch = FactBatch::new(saved_schema);
        for entry in entries {
            let source_row = match entry.state {
                DesiredState::Present { row, .. } | DesiredState::Retracted { row, .. } => row,
            };
            batch.add(RowKind::Kind(kind_map.saved_kind));
            for (saved_idx, property) in saved_kind_schema.properties.iter().enumerate() {
                if property.role != PropertyRole::Key {
                    continue;
                }
                let saved_prop = property_id_from_index(saved_idx)
                    .map_err(|err| EngineError::Internal(err.to_string()))?;
                let decl_prop =
                    kind_map
                        .saved_to_decl
                        .get(saved_idx)
                        .copied()
                        .ok_or_else(|| {
                            EngineError::Internal("saved property mapping missing".to_owned())
                        })?;
                let value = source_row
                    .batch
                    .get(source_row.row, decl_prop)
                    .ok_or_else(|| EngineError::Internal("missing key property slot".to_owned()))?;
                batch
                    .set(saved_prop, value)
                    .map_err(|err| EngineError::Internal(err.to_string()))?;
            }
        }
        return Ok(batch);
    }

    let mut batch = FactBatch::new(declared_schema);
    for entry in entries {
        let source_row = match entry.state {
            DesiredState::Present { row, .. } | DesiredState::Retracted { row, .. } => row,
        };
        batch.add(RowKind::Kind(decl_kind));
        for (prop_index, property) in decl_kind_schema.properties.iter().enumerate() {
            if property.role != PropertyRole::Key {
                continue;
            }
            let prop_id = property_id_from_index(prop_index)
                .map_err(|err| EngineError::Internal(err.to_string()))?;
            let value = source_row
                .batch
                .get(source_row.row, prop_id)
                .ok_or_else(|| EngineError::Internal("missing key property slot".to_owned()))?;
            batch
                .set(prop_id, value)
                .map_err(|err| EngineError::Internal(err.to_string()))?;
        }
    }
    Ok(batch)
}

#[derive(Debug)]
struct PlannedWrite<'a> {
    fact: Option<FactId>,
    content: VersionContent<'a>,
    note: &'a str,
}

fn plan_targeted<'a>(
    kind_schema: &Kind,
    stored: &[Option<StoredFact>],
    plan: &KindPlan<'a>,
    counts: &mut ChangeCounts,
) -> Result<Vec<PlannedWrite<'a>>, EngineError> {
    if stored.len() != plan.entries.len() {
        return Err(EngineError::Internal(format!(
            "facts_by_key returned {} entries for {} requested keys",
            stored.len(),
            plan.entries.len()
        )));
    }
    let expected_key_len = key_property_count(kind_schema);
    let mut writes = Vec::new();
    for (entry, existing) in plan.entries.iter().zip(stored.iter()) {
        if let Some(fact) = existing
            && (fact.key.len() != expected_key_len || fact.key != entry.key)
        {
            return Err(EngineError::Internal(
                "facts_by_key returned a fact with a mismatched key".to_owned(),
            ));
        }
        if let Some(write) = decide_transition(kind_schema, existing.as_ref(), entry.state, counts)?
        {
            writes.push(write);
        }
    }
    Ok(writes)
}

fn plan_rescan<'a>(
    kind_schema: &Kind,
    stored: &[StoredFact],
    plan: &KindPlan<'a>,
    rescan_note: &'a str,
    counts: &mut ChangeCounts,
) -> Result<Vec<PlannedWrite<'a>>, EngineError> {
    let expected_key_len = key_property_count(kind_schema);
    let mut by_key: HashMap<&[Fingerprint], &StoredFact> = HashMap::with_capacity(stored.len());
    for fact in stored {
        if fact.key.len() != expected_key_len {
            return Err(EngineError::Internal(
                "facts_of_kind returned a fact with an unexpected key length".to_owned(),
            ));
        }
        if by_key.insert(fact.key.as_slice(), fact).is_some() {
            return Err(EngineError::Internal(
                "facts_of_kind returned duplicate facts for the same key".to_owned(),
            ));
        }
    }

    let mut writes = Vec::new();
    for entry in &plan.entries {
        let existing = by_key.get(entry.key.as_slice()).copied();
        if let Some(write) = decide_transition(kind_schema, existing, entry.state, counts)? {
            writes.push(write);
        }
    }

    for fact in stored {
        if plan.index_by_key.contains_key(&fact.key) {
            continue;
        }
        if matches!(fact.content, StoredContent::Present(_)) {
            counts.retracted = inc_count(counts.retracted)?;
            writes.push(PlannedWrite {
                fact: Some(fact.fact),
                content: VersionContent::Retraction,
                note: rescan_note,
            });
        }
    }

    Ok(writes)
}

fn decide_transition<'a>(
    kind_schema: &Kind,
    existing: Option<&StoredFact>,
    desired: DesiredState<'a>,
    counts: &mut ChangeCounts,
) -> Result<Option<PlannedWrite<'a>>, EngineError> {
    match (existing, desired) {
        (None, DesiredState::Present { row, note }) => {
            counts.added = inc_count(counts.added)?;
            Ok(Some(PlannedWrite {
                fact: None,
                content: VersionContent::Values(row),
                note,
            }))
        }
        (
            Some(StoredFact {
                fact,
                content: StoredContent::Retracted,
                ..
            }),
            DesiredState::Present { row, note },
        ) => {
            counts.added = inc_count(counts.added)?;
            Ok(Some(PlannedWrite {
                fact: Some(*fact),
                content: VersionContent::Values(row),
                note,
            }))
        }
        (
            None
            | Some(StoredFact {
                content: StoredContent::Retracted,
                ..
            }),
            DesiredState::Retracted { .. },
        ) => {
            counts.unchanged = inc_count(counts.unchanged)?;
            Ok(None)
        }
        (
            Some(StoredFact {
                fact,
                content: StoredContent::Present(stored_values),
                ..
            }),
            DesiredState::Present { row, note },
        ) => {
            if values_equal(kind_schema, stored_values, row)? {
                counts.unchanged = inc_count(counts.unchanged)?;
                Ok(None)
            } else {
                counts.changed = inc_count(counts.changed)?;
                Ok(Some(PlannedWrite {
                    fact: Some(*fact),
                    content: VersionContent::Values(row),
                    note,
                }))
            }
        }
        (
            Some(StoredFact {
                fact,
                content: StoredContent::Present(_),
                ..
            }),
            DesiredState::Retracted { note, .. },
        ) => {
            counts.retracted = inc_count(counts.retracted)?;
            Ok(Some(PlannedWrite {
                fact: Some(*fact),
                content: VersionContent::Retraction,
                note,
            }))
        }
    }
}

fn values_equal(
    kind_schema: &Kind,
    stored_values: &[Option<StoredValue>],
    incoming_row: BatchRow<'_>,
) -> Result<bool, EngineError> {
    if stored_values.len() != kind_schema.properties.len() {
        return Err(EngineError::Internal(format!(
            "stored fact has {} properties, schema expects {}",
            stored_values.len(),
            kind_schema.properties.len()
        )));
    }
    for (index, property) in kind_schema.properties.iter().enumerate() {
        let prop_id =
            property_id_from_index(index).map_err(|err| EngineError::Internal(err.to_string()))?;
        let stored = stored_values
            .get(index)
            .ok_or_else(|| EngineError::Internal("stored value index out of range".to_owned()))?;
        let incoming = incoming_row
            .batch
            .get(incoming_row.row, prop_id)
            .ok_or_else(|| EngineError::Internal("incoming property slot missing".to_owned()))?;

        let equal = if property.property_type == PropertyType::File {
            match (stored, incoming) {
                (None, Value::Missing) => true,
                (None, Value::File { .. }) | (Some(StoredValue::File { .. }), Value::Missing) => {
                    false
                }
                (
                    Some(StoredValue::File {
                        folder: sf,
                        path: sp,
                        hash: sh,
                    }),
                    Value::File {
                        folder: vf,
                        path: vp,
                        meta,
                    },
                ) => sf.as_deref() == vf && sp.as_str() == vp && *sh == meta.hash,
                (Some(StoredValue::Fingerprint(_)), _)
                | (
                    Some(StoredValue::File { .. }) | None,
                    Value::Integer(_)
                    | Value::Timestamp(_)
                    | Value::Boolean(_)
                    | Value::Text(_)
                    | Value::Bytes(_)
                    | Value::Hash(_)
                    | Value::Fingerprint(_),
                ) => {
                    return Err(EngineError::Internal(format!(
                        "mismatched stored/incoming value for file property '{}'",
                        property.name
                    )));
                }
            }
        } else {
            match (stored, incoming) {
                (None, Value::Missing) => true,
                (None, _) | (Some(StoredValue::Fingerprint(_)), Value::Missing) => false,
                (Some(StoredValue::Fingerprint(sfp)), value) => {
                    let vfp = Fingerprint::of(value).ok_or_else(|| {
                        EngineError::Internal("failed to fingerprint incoming value".to_owned())
                    })?;
                    *sfp == vfp
                }
                (Some(StoredValue::File { .. }), _) => {
                    return Err(EngineError::Internal(format!(
                        "unexpected file value stored for non-file property '{}'",
                        property.name
                    )));
                }
            }
        };

        if !equal {
            return Ok(false);
        }
    }
    Ok(true)
}

fn key_property_count(kind_schema: &Kind) -> usize {
    kind_schema
        .properties
        .iter()
        .filter(|property| property.role == PropertyRole::Key)
        .count()
}

fn inc_count(count: u32) -> Result<u32, EngineError> {
    count
        .checked_add(1)
        .ok_or_else(|| EngineError::Internal("change count overflow".to_owned()))
}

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
    DeclarationError, FactId, Kind, KindId, PartitionId, PropertyRole, PropertyType, Schema,
    VersionId,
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
    needs_migration: bool,
}

impl<D: Database> Engine<D> {
    /// Opens an engine over `database` for `schema`, checking whether migration is needed.
    pub fn open(mut database: D, schema: Schema) -> Result<Self, EngineError> {
        schema.validate_keys_present()?;
        let saved = database.read_schema()?;
        let needs_migration = saved.as_ref() != Some(&schema);
        Ok(Self {
            database,
            schema,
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
        let result = (|| -> Result<(), EngineError> {
            if let Some(saved) = self.database.read_schema()? {
                if saved == self.schema {
                    self.database.commit()?;
                    return Ok(());
                }
                return Err(EngineError::MigrationRefused);
            }
            self.database.create_tables(&self.schema)?;
            self.database.commit()?;
            Ok(())
        })();
        if result.is_err() {
            roll_back(&mut self.database);
        } else {
            self.needs_migration = false;
        }
        result
    }

    /// Opens, creates, or opens-or-creates a partition matching `key`.
    pub fn open_partition(
        &mut self,
        key: &FactBatch,
        mode: PartitionMode,
    ) -> Result<PartitionId, EngineError> {
        self.require_migrated()?;
        validate_partition_key(&self.schema, key)?;
        match mode {
            PartitionMode::Open => self
                .database
                .find_partition(key)?
                .ok_or(EngineError::PartitionNotFound),
            PartitionMode::Create => self.create_partition(key),
            PartitionMode::OpenOrCreate => {
                if let Some(existing) = self.database.find_partition(key)? {
                    return Ok(existing);
                }
                self.open_or_create_in_tx(key)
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
        Ok(self
            .database
            .current_page(partition, kind, filter, after, max_rows, cancelled)?)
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
        let mut new_fact_count: usize = 0;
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

            let writes = if let Some(rescan_note) = plan.rescan_note {
                let stored = self.database.facts_of_kind(partition, kind_id)?;
                plan_rescan(kind_schema, &stored, plan, rescan_note, &mut counts)?
            } else {
                let key_batch = build_key_batch(&self.schema, kind_id, kind_schema, &plan.entries)?;
                let key_rows: Vec<BatchRow<'_>> = (0..key_batch.len())
                    .map(|row| BatchRow {
                        batch: &key_batch,
                        row,
                    })
                    .collect();
                let stored = self.database.facts_by_key(partition, kind_id, &key_rows)?;
                plan_targeted(kind_schema, &stored, plan, &mut counts)?
            };

            for write in &writes {
                if write.fact.is_none() {
                    new_fact_count = new_fact_count
                        .checked_add(1)
                        .ok_or_else(|| EngineError::Internal("fact count overflow".to_owned()))?;
                }
            }
            version_count = version_count
                .checked_add(writes.len())
                .ok_or_else(|| EngineError::Internal("version count overflow".to_owned()))?;

            if !writes.is_empty() {
                kind_writes.push((kind_id, writes));
            }
        }

        let total_ids = new_fact_count
            .checked_add(version_count)
            .ok_or_else(|| EngineError::Internal("id allocation count overflow".to_owned()))?;
        let mut next_id = if total_ids > 0 {
            let count_u32 = u32::try_from(total_ids).map_err(|err| {
                EngineError::Internal(format!("id allocation count exceeds u32: {err}"))
            })?;
            Some(self.database.take_ids(count_u32)?)
        } else {
            None
        };

        for (kind_id, writes) in kind_writes {
            let mut versions = Vec::with_capacity(writes.len());
            for write in writes {
                let fact = match write.fact {
                    Some(existing) => existing,
                    None => FactId(take_next_id(&mut next_id)?),
                };
                let version = VersionId(take_next_id(&mut next_id)?);
                versions.push(NewVersion {
                    version,
                    fact,
                    content: write.content,
                    note: write.note,
                    recorded_at,
                });
            }
            self.database
                .insert_versions(partition, kind_id, &versions)?;
        }

        check_cancelled(cancelled)?;
        self.database.commit()?;
        Ok(counts)
    }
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
    schema: &Schema,
    kind: KindId,
    kind_schema: &Kind,
    entries: &[DesiredEntry<'_>],
) -> Result<FactBatch, EngineError> {
    let mut batch = FactBatch::new(schema);
    for entry in entries {
        let source_row = match entry.state {
            DesiredState::Present { row, .. } | DesiredState::Retracted { row, .. } => row,
        };
        batch.add(RowKind::Kind(kind));
        for (prop_index, property) in kind_schema.properties.iter().enumerate() {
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

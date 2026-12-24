//! End-to-end tests for the C ABI exported by `facts-ffi`.

mod closing;
mod running;

use std::fs;
use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use crate::batch::{
    FactsBatch, facts_batch_add, facts_batch_clear, facts_batch_create, facts_batch_free,
    facts_batch_set_file, facts_batch_set_fingerprint, facts_batch_set_hash,
    facts_batch_set_integer, facts_batch_set_text, facts_batch_set_timestamp,
};
use crate::changes::{
    FactsChangeSet, facts_change_set_create, facts_change_set_free, facts_change_set_record,
    facts_change_set_rescan, facts_change_set_retract, facts_change_set_save,
};
use crate::data::{
    FactsData, FactsRow, facts_data_free, facts_get_file, facts_get_fingerprint, facts_get_hash,
    facts_get_integer, facts_get_text, facts_get_timestamp, facts_row_count,
};
use crate::engine::{
    FactsOpenOptions, facts_cancel, facts_cancel_close, facts_cancel_create, facts_close,
    facts_kind_id, facts_migrate, facts_open, facts_partition_close, facts_partition_open,
    facts_property_id,
};
use crate::error::{FactsError, FactsErrorCode, FactsText, FactsTexts};
use crate::files::{
    facts_hash, facts_hasher_close, facts_hasher_create, facts_hasher_finish, facts_hasher_update,
    facts_input_file,
};
use crate::handles::{FactsCancel, FactsEngine, FactsHasher, FactsPartition, FactsQuery};
use crate::query::{
    FactsFilter, facts_filter_and, facts_filter_create, facts_filter_fingerprint,
    facts_filter_free, facts_filter_hash, facts_filter_integer, facts_filter_missing,
    facts_filter_not, facts_filter_or, facts_filter_text, facts_filter_timestamp,
    facts_query_close, facts_query_current, facts_query_next,
};
use crate::reports::{
    facts_get_candidate, facts_get_collision, facts_get_manual_entry,
    facts_get_outdated_manual_entry,
};
use crate::schema::{
    FactsPropertyDeclaration, FactsSchema, facts_schema_add_input_folder, facts_schema_add_kind,
    facts_schema_add_property, facts_schema_create, facts_schema_free,
};
use crate::types::{
    FACTS_PARTITION_KEY, FactsFile, FactsFileValue, FactsHash, FactsKeep, FactsKindId,
    FactsOpenMode, FactsPartitionMode, FactsPropertyFlags, FactsPropertyId, FactsTimestamp,
    FactsType,
};

/// The property of the partition key.
const TENANT: FactsPropertyId = FactsPropertyId { number: 0 };
const NO_FOLDERS: FactsTexts = FactsTexts {
    items: null(),
    count: 0,
};
const NO_CANCEL: FactsCancel = FactsCancel { id: 0 };
const KEY: u32 = FactsPropertyFlags::FactsPropertyKey.bits();
const OPTIONAL: u32 = FactsPropertyFlags::FactsPropertyOptional.bits();

/// A row of the first row set, the only one in a page of facts.
fn row_at(row: u32) -> FactsRow {
    FactsRow { row_set: 0, row }
}

fn texts(items: &[FactsText]) -> FactsTexts {
    FactsTexts {
        items: items.as_ptr(),
        count: u32::try_from(items.len()).unwrap_or(u32::MAX),
    }
}

fn txt(s: &str) -> FactsText {
    FactsText {
        data: s.as_ptr(),
        length: s.len(),
    }
}

fn empty_txt() -> FactsText {
    FactsText {
        data: null(),
        length: 0,
    }
}

fn read_bytes<'a>(text: FactsText) -> &'a [u8] {
    if text.length == 0 {
        return &[];
    }
    // SAFETY: test helpers only read `FactsText` returned by the engine while its owner is alive.
    unsafe { std::slice::from_raw_parts(text.data, text.length) }
}

fn read_text<'a>(text: FactsText) -> &'a str {
    match std::str::from_utf8(read_bytes(text)) {
        Ok(s) => s,
        Err(err) => {
            assert!(err.valid_up_to() == usize::MAX, "invalid UTF-8: {err}");
            ""
        }
    }
}

fn read_detail(error: &FactsError) -> String {
    let mut bytes = Vec::with_capacity(error.detail_length);
    for slot in error.detail.iter().take(error.detail_length) {
        // SAFETY: bytes before `detail_length` were initialized by `FactsError::from`.
        bytes.push(unsafe { slot.assume_init() });
    }
    match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(err) => {
            assert!(
                err.utf8_error().valid_up_to() == usize::MAX,
                "invalid detail UTF-8"
            );
            String::new()
        }
    }
}

fn remove_dir_quietly(dir: &Path) {
    if fs::remove_dir_all(dir).is_err() {
        // Best-effort cleanup of temp test directory.
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = facts_test_support::temp_root()
        .join(format!("facts-ffi-test-{}-{name}", std::process::id()));
    remove_dir_quietly(&dir);
    let created = fs::create_dir_all(&dir);
    assert!(created.is_ok(), "failed to create temp dir: {created:?}");
    dir
}

fn assume_init<T>(value: MaybeUninit<T>) -> T {
    // SAFETY: callers only call this after an FFI function returned `FACTS_OK`.
    unsafe { value.assume_init() }
}

fn as_ref<'a, T>(ptr: *const T) -> &'a T {
    assert!(!ptr.is_null(), "unexpected null pointer");
    // SAFETY: asserted non-null and owned by the test until explicitly freed.
    unsafe { &*ptr }
}

fn as_mut<'a, T>(ptr: *mut T) -> &'a mut T {
    assert!(!ptr.is_null(), "unexpected null pointer");
    // SAFETY: asserted non-null and uniquely owned by the test until explicitly freed.
    unsafe { &mut *ptr }
}

fn free_schema(ptr: *mut FactsSchema) {
    // SAFETY: test passes NULL or a live pointer returned by `facts_schema_create`.
    unsafe { facts_schema_free(ptr) };
}

fn free_batch(ptr: *mut FactsBatch) {
    // SAFETY: test passes NULL or a live pointer returned by `facts_batch_create`.
    unsafe { facts_batch_free(ptr) };
}

fn free_data(ptr: *mut FactsData) {
    // SAFETY: test passes NULL or a live pointer returned by `facts_query_next`.
    unsafe { facts_data_free(ptr) };
}

fn free_filter(ptr: *mut FactsFilter) {
    // SAFETY: test passes NULL or a live pointer returned by `facts_filter_create`.
    unsafe { facts_filter_free(ptr) };
}

fn free_change_set(ptr: *mut FactsChangeSet) {
    // SAFETY: test passes NULL or a live pointer returned by `facts_change_set_create`.
    unsafe { facts_change_set_free(ptr) };
}

fn poisoned_uninit<T>() -> MaybeUninit<T> {
    let mut value = MaybeUninit::<T>::uninit();
    // SAFETY: writing arbitrary bytes into `MaybeUninit<T>` is always valid.
    unsafe {
        value.as_mut_ptr().write_bytes(0xAA, 1);
    }
    value
}

fn hash_str(s: &str) -> FactsHash {
    let mut out = poisoned_uninit();
    assert_eq!(facts_hash(txt(s), Some(&mut out)), FactsErrorCode::FactsOk);
    assume_init(out)
}

/// What C can pass for an enum, but Rust must not hold as one.
fn unknown_enum<T>() -> MaybeUninit<T> {
    poisoned_uninit()
}

fn add_prop(
    schema: &mut FactsSchema,
    kind: FactsKindId,
    name: &str,
    ty: FactsType,
    keep: FactsKeep,
    flags: u32,
) -> FactsPropertyId {
    let mut out = MaybeUninit::uninit();
    let mut err = MaybeUninit::uninit();
    let code = facts_schema_add_property(
        Some(schema),
        kind,
        Some(&FactsPropertyDeclaration {
            name: txt(name),
            r#type: MaybeUninit::new(ty),
            keep: MaybeUninit::new(keep),
            flags,
        }),
        Some(&mut out),
        Some(&mut err),
    );
    assert_eq!(code, FactsErrorCode::FactsOk);
    assume_init(out)
}

struct FullSchemaIds {
    kind: FactsKindId,
    p_key: FactsPropertyId,
    p_int: FactsPropertyId,
    p_ts: FactsPropertyId,
    p_bool: FactsPropertyId,
    p_text: FactsPropertyId,
    p_bytes: FactsPropertyId,
    p_hash: FactsPropertyId,
    p_fp: FactsPropertyId,
    p_file: FactsPropertyId,
    p_opt: FactsPropertyId,
}

fn add_item_properties(schema: &mut FactsSchema, k: FactsKindId) -> FullSchemaIds {
    let val = FactsKeep::FactsKeepValue;
    let p_key = add_prop(schema, k, "id", FactsType::FactsText, val, KEY);
    let p_int = add_prop(schema, k, "count", FactsType::FactsInteger, val, 0);
    let p_ts = add_prop(schema, k, "when", FactsType::FactsTimestamp, val, 0);
    let p_bool = add_prop(schema, k, "active", FactsType::FactsBoolean, val, 0);
    let p_text = add_prop(schema, k, "label", FactsType::FactsText, val, 0);
    let p_bytes = add_prop(schema, k, "raw", FactsType::FactsBytes, val, 0);
    let p_hash = add_prop(
        schema,
        k,
        "secret",
        FactsType::FactsText,
        FactsKeep::FactsKeepHash,
        0,
    );
    let p_fp = add_prop(
        schema,
        k,
        "tag",
        FactsType::FactsBytes,
        FactsKeep::FactsKeepFingerprint,
        0,
    );
    let p_file = add_prop(schema, k, "source", FactsType::FactsFile, val, 0);
    let p_opt = add_prop(schema, k, "note", FactsType::FactsInteger, val, OPTIONAL);
    FullSchemaIds {
        kind: k,
        p_key,
        p_int,
        p_ts,
        p_bool,
        p_text,
        p_bytes,
        p_hash,
        p_fp,
        p_file,
        p_opt,
    }
}

fn build_full_schema() -> (*mut FactsSchema, FullSchemaIds) {
    let mut err = MaybeUninit::uninit();
    let mut schema_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_schema_create(Some(&mut schema_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let schema_ptr = assume_init(schema_ptr);
    let schema = as_mut(schema_ptr);
    assert_eq!(
        facts_schema_add_input_folder(Some(schema), txt("docs"), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_schema_add_input_folder(Some(schema), txt("extra"), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let p_part = add_prop(
        schema,
        FACTS_PARTITION_KEY,
        "tenant",
        FactsType::FactsText,
        FactsKeep::FactsKeepValue,
        KEY,
    );
    assert_eq!(p_part, TENANT);

    let mut kind = MaybeUninit::uninit();
    assert_eq!(
        facts_schema_add_kind(Some(schema), txt("item"), Some(&mut kind), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let ids = add_item_properties(schema, assume_init(kind));
    (schema_ptr, ids)
}

/// Everything but the path is zero.
fn open_options(path: &str) -> FactsOpenOptions {
    // SAFETY: numbers and pointers may be zero.
    let zeroed: FactsOpenOptions = unsafe { MaybeUninit::zeroed().assume_init() };
    FactsOpenOptions {
        path: txt(path),
        ..zeroed
    }
}

fn open_engine(path: &str, mode: FactsOpenMode, schema: &FactsSchema) -> (FactsEngine, bool) {
    let mut err = MaybeUninit::uninit();
    let mut engine = MaybeUninit::uninit();
    let mut needs_migrate = MaybeUninit::uninit();
    let code = facts_open(
        Some(&FactsOpenOptions {
            mode: MaybeUninit::new(mode),
            busy_timeout_ms: 5_000,
            ..open_options(path)
        }),
        Some(schema),
        Some(&mut engine),
        Some(&mut needs_migrate),
        Some(&mut err),
    );
    assert_eq!(code, FactsErrorCode::FactsOk);
    (assume_init(engine), assume_init(needs_migrate))
}

fn make_partition_key_batch(engine: FactsEngine, tenant: &str) -> *mut FactsBatch {
    let mut err = MaybeUninit::uninit();
    let mut key_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_batch_create(engine, Some(&mut key_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let key_ptr = assume_init(key_ptr);
    let key = as_mut(key_ptr);
    assert_eq!(
        facts_batch_add(Some(key), FACTS_PARTITION_KEY, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_batch_set_text(Some(key), TENANT, txt(tenant), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    key_ptr
}

fn open_partition(
    engine: FactsEngine,
    tenant: &str,
    folders: &[FactsText],
    mode: FactsPartitionMode,
) -> FactsPartition {
    let mut err = MaybeUninit::uninit();
    let key_ptr = make_partition_key_batch(engine, tenant);
    let mut partition = MaybeUninit::uninit();
    // SAFETY: `folders` is valid during the call.
    let code = unsafe {
        facts_partition_open(
            engine,
            Some(as_ref(key_ptr)),
            MaybeUninit::new(mode),
            texts(folders),
            Some(&mut partition),
            Some(&mut err),
        )
    };
    assert_eq!(code, FactsErrorCode::FactsOk);
    free_batch(key_ptr);
    assume_init(partition)
}

struct ItemSpec<'a> {
    key: &'a str,
    count: i64,
    ticks: i64,
    active: bool,
    label: &'a str,
    raw: &'a [u8],
    hash: &'a FactsHash,
    fp: &'a [u8],
    file: &'a FactsFile,
    note: Option<i64>,
}

fn add_item(batch: &mut FactsBatch, ids: &FullSchemaIds, item: &ItemSpec<'_>) {
    let mut err = MaybeUninit::uninit();
    assert_eq!(
        facts_batch_add(Some(batch), ids.kind, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_batch_set_text(Some(batch), ids.p_key, txt(item.key), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_batch_set_integer(Some(batch), ids.p_int, item.count, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_batch_set_timestamp(
            Some(batch),
            ids.p_ts,
            FactsTimestamp { ticks: item.ticks },
            Some(&mut err)
        ),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_batch_set_integer(
            Some(batch),
            ids.p_bool,
            i64::from(item.active),
            Some(&mut err)
        ),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_batch_set_text(Some(batch), ids.p_text, txt(item.label), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_batch_set_text(
            Some(batch),
            ids.p_bytes,
            FactsText {
                data: item.raw.as_ptr(),
                length: item.raw.len(),
            },
            Some(&mut err)
        ),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_batch_set_hash(Some(batch), ids.p_hash, Some(item.hash), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_batch_set_fingerprint(
            Some(batch),
            ids.p_fp,
            FactsText {
                data: item.fp.as_ptr(),
                length: item.fp.len(),
            },
            Some(&mut err)
        ),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_batch_set_file(
            Some(batch),
            ids.p_file,
            txt("docs"),
            txt("a.bin"),
            Some(item.file),
            Some(&mut err)
        ),
        FactsErrorCode::FactsOk
    );
    if let Some(n) = item.note {
        assert_eq!(
            facts_batch_set_integer(Some(batch), ids.p_opt, n, Some(&mut err)),
            FactsErrorCode::FactsOk
        );
    }
}

fn count_filtered_rows(partition: FactsPartition, kind: FactsKindId, filter: &FactsFilter) -> u32 {
    let mut err = MaybeUninit::uninit();
    let mut query = MaybeUninit::uninit();
    assert_eq!(
        facts_query_current(
            partition,
            kind,
            Some(filter),
            Some(&mut query),
            Some(&mut err)
        ),
        FactsErrorCode::FactsOk
    );
    let query: FactsQuery = assume_init(query);
    let mut data_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_query_next(query, 10, NO_CANCEL, Some(&mut data_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let data_ptr = assume_init(data_ptr);
    let mut row_count = MaybeUninit::uninit();
    assert_eq!(
        facts_row_count(Some(as_ref(data_ptr)), 0, Some(&mut row_count)),
        FactsErrorCode::FactsOk
    );
    free_data(data_ptr);
    assert_eq!(
        facts_query_close(query, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assume_init(row_count)
}

#[test]
fn schema_validation_and_free_null() {
    let mut err = MaybeUninit::uninit();
    let mut schema_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_schema_create(Some(&mut schema_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let schema_ptr = assume_init(schema_ptr);
    let schema = as_mut(schema_ptr);
    let mut kind = MaybeUninit::uninit();
    assert_eq!(
        facts_schema_add_kind(Some(schema), txt("item"), Some(&mut kind), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let k = assume_init(kind);
    let mut prop = MaybeUninit::uninit();
    // 4 is planned for indexed properties, which do not exist yet.
    for unknown_flag in [4, 8] {
        assert_eq!(
            facts_schema_add_property(
                Some(schema),
                k,
                Some(&FactsPropertyDeclaration {
                    name: txt("a"),
                    r#type: MaybeUninit::new(FactsType::FactsInteger),
                    keep: MaybeUninit::new(FactsKeep::FactsKeepValue),
                    flags: unknown_flag
                }),
                Some(&mut prop),
                Some(&mut err),
            ),
            FactsErrorCode::FactsErrorInvalidDeclaration
        );
    }
    assert_eq!(
        facts_schema_add_property(
            Some(schema),
            k,
            Some(&FactsPropertyDeclaration {
                name: txt("b"),
                r#type: MaybeUninit::new(FactsType::FactsInteger),
                keep: MaybeUninit::new(FactsKeep::FactsKeepValue),
                flags: KEY | OPTIONAL
            }),
            Some(&mut prop),
            Some(&mut err),
        ),
        FactsErrorCode::FactsErrorInvalidDeclaration
    );
    let mut dup = MaybeUninit::uninit();
    assert_eq!(
        facts_schema_add_kind(Some(schema), txt("item"), Some(&mut dup), Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidDeclaration
    );
    free_schema(schema_ptr);
    free_schema(null_mut());
    free_batch(null_mut());
    free_data(null_mut());
    free_filter(null_mut());
    free_change_set(null_mut());
}

#[test]
fn hash_and_streaming_hasher_lifecycle() {
    let mut err = MaybeUninit::uninit();
    let direct = hash_str("hello world from factslib");
    assert_eq!(
        facts_hash(empty_txt(), None),
        FactsErrorCode::FactsErrorInvalidArgument
    );

    let mut hasher = MaybeUninit::uninit();
    assert_eq!(
        facts_hasher_create(Some(&mut hasher), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let hasher = assume_init(hasher);
    assert_ne!(hasher.id, 0);
    assert_eq!(
        facts_hasher_update(hasher, txt("hello "), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_hasher_update(hasher, txt("world from factslib"), Some(&mut err)),
        FactsErrorCode::FactsOk
    );

    let mut streamed = MaybeUninit::uninit();
    assert_eq!(
        facts_hasher_finish(hasher, Some(&mut streamed), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(assume_init(streamed), direct);
    assert_eq!(
        facts_hasher_update(hasher, txt("x"), Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    assert_eq!(
        facts_hasher_finish(hasher, Some(&mut streamed), Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    assert_eq!(
        facts_hasher_close(hasher, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_hasher_close(hasher, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidHandle
    );
    assert_eq!(
        facts_hasher_update(FactsHasher { id: 0 }, empty_txt(), Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidHandle
    );
}

#[test]
fn open_migrate_and_child_handle_invalidation() {
    let dir = temp_dir("open-migrate");
    let db_path = dir.join("facts.db").to_string_lossy().into_owned();
    let (schema_ptr, ids) = build_full_schema();
    let schema = as_ref(schema_ptr);
    let mut err = MaybeUninit::uninit();

    let (engine, needs_migrate) = open_engine(&db_path, FactsOpenMode::FactsOpenOrCreate, schema);
    assert!(needs_migrate);

    let mut looked_kind = MaybeUninit::uninit();
    assert_eq!(
        facts_kind_id(engine, txt("item"), Some(&mut looked_kind), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(assume_init(looked_kind), ids.kind);
    let mut looked_prop = MaybeUninit::uninit();
    assert_eq!(
        facts_property_id(
            engine,
            ids.kind,
            txt("source"),
            Some(&mut looked_prop),
            Some(&mut err),
        ),
        FactsErrorCode::FactsOk
    );
    assert_eq!(assume_init(looked_prop), ids.p_file);

    let key_ptr = make_partition_key_batch(engine, "p1");
    let folders = [empty_txt(), empty_txt()];
    let mut p_out = MaybeUninit::uninit();
    // SAFETY: `folders` has 2 valid entries.
    let pre_migrate = unsafe {
        facts_partition_open(
            engine,
            Some(as_ref(key_ptr)),
            MaybeUninit::new(FactsPartitionMode::FactsPartitionCreate),
            texts(&folders),
            Some(&mut p_out),
            Some(&mut err),
        )
    };
    assert_eq!(pre_migrate, FactsErrorCode::FactsErrorNeedsMigration);
    free_batch(key_ptr);

    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let partition = open_partition(
        engine,
        "p1",
        &folders,
        FactsPartitionMode::FactsPartitionCreate,
    );
    let mut query = MaybeUninit::uninit();
    assert_eq!(
        facts_query_current(partition, ids.kind, None, Some(&mut query), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let query = assume_init(query);

    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);
    assert_eq!(
        facts_close(engine, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidHandle
    );
    assert_eq!(
        facts_partition_close(partition, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidHandle
    );
    assert_eq!(
        facts_query_close(query, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidHandle
    );

    let (reopened, reopened_migrate) =
        open_engine(&db_path, FactsOpenMode::FactsOpenExisting, schema);
    assert!(!reopened_migrate);
    assert_eq!(
        facts_close(reopened, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    free_schema(schema_ptr);
    remove_dir_quietly(&dir);
}

#[test]
fn reopen_with_different_schema_refuses_migration() {
    let dir = temp_dir("migration-refused");
    let db_path = dir.join("facts.db").to_string_lossy().into_owned();
    let (schema_ptr, _) = build_full_schema();
    let mut err = MaybeUninit::uninit();
    let (engine, _) = open_engine(
        &db_path,
        FactsOpenMode::FactsOpenOrCreate,
        as_ref(schema_ptr),
    );
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);

    let mut other_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_schema_create(Some(&mut other_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let other_ptr = assume_init(other_ptr);
    let other = as_mut(other_ptr);
    let mut other_kind = MaybeUninit::uninit();
    assert_eq!(
        facts_schema_add_kind(
            Some(other),
            txt("different"),
            Some(&mut other_kind),
            Some(&mut err),
        ),
        FactsErrorCode::FactsOk
    );
    let _ = add_prop(
        other,
        assume_init(other_kind),
        "id",
        FactsType::FactsText,
        FactsKeep::FactsKeepValue,
        KEY,
    );
    let (engine2, needs_migrate) = open_engine(&db_path, FactsOpenMode::FactsOpenExisting, other);
    assert!(needs_migrate);
    assert_eq!(
        facts_migrate(engine2, Some(&mut err)),
        FactsErrorCode::FactsErrorMigrationRefused
    );
    assert_eq!(
        facts_close(engine2, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    free_schema(other_ptr);
    free_schema(schema_ptr);
    remove_dir_quietly(&dir);
}

/// The operating system's code of a call that fails with `FactsErrorInputFile`.
fn input_file_os_error(partition: FactsPartition, folder: &str, path: &str) -> i32 {
    let mut err = MaybeUninit::uninit();
    let code = facts_input_file(
        partition,
        txt(folder),
        txt(path),
        true,
        NO_CANCEL,
        Some(&mut MaybeUninit::uninit()),
        Some(&mut err),
    );
    assert_eq!(code, FactsErrorCode::FactsErrorInputFile);
    // SAFETY: this code sets `file`.
    unsafe { assume_init(err).data.file }.os_error_code
}

fn call_input_file_err(
    partition: FactsPartition,
    folder: &str,
    path: &str,
    cancel: FactsCancel,
) -> (FactsErrorCode, String) {
    let mut err = MaybeUninit::uninit();
    let code = facts_input_file(
        partition,
        txt(folder),
        txt(path),
        true,
        cancel,
        Some(&mut MaybeUninit::uninit()),
        Some(&mut err),
    );
    let detail = if code == FactsErrorCode::FactsOk {
        String::new()
    } else {
        read_detail(&assume_init(err))
    };
    (code, detail)
}

#[test]
fn input_file_hashing_traversal_and_cancel() {
    let dir = temp_dir("input-file");
    let docs_dir = dir.join("docs");
    assert!(fs::create_dir_all(&docs_dir).is_ok());
    assert!(fs::write(docs_dir.join("hello.txt"), b"file contents").is_ok());
    let docs_str = docs_dir.to_string_lossy().into_owned();

    let (schema_ptr, _) = build_full_schema();
    let mut err = MaybeUninit::uninit();
    let (engine, _) = open_engine(
        ":memory:",
        FactsOpenMode::FactsOpenOrCreate,
        as_ref(schema_ptr),
    );
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let folders = [txt(&docs_str), empty_txt()];
    let partition = open_partition(
        engine,
        "files",
        &folders,
        FactsPartitionMode::FactsPartitionCreate,
    );

    let mut meta = MaybeUninit::uninit();
    assert_eq!(
        facts_input_file(
            partition,
            txt("docs"),
            txt("hello.txt"),
            true,
            NO_CANCEL,
            Some(&mut meta),
            Some(&mut err),
        ),
        FactsErrorCode::FactsOk
    );
    let meta = assume_init(meta);
    assert_eq!(meta.size, 13);
    assert_eq!(meta.hash, hash_str("file contents"));

    let reuse_code = facts_input_file(
        partition,
        txt("docs"),
        txt("hello.txt"),
        false,
        NO_CANCEL,
        Some(&mut MaybeUninit::uninit()),
        Some(&mut err),
    );
    assert_refused(
        reuse_code,
        &err,
        "`always_hash` must be true: reusing the hash of a file is not supported yet",
        "",
    );

    let (missing_code, missing_detail) =
        call_input_file_err(partition, "docs", "missing.txt", NO_CANCEL);
    assert_eq!(missing_code, FactsErrorCode::FactsErrorInputFile);
    assert!(missing_detail.contains("missing.txt"));
    // "File not found" is 2 on both Linux and Windows.
    assert_eq!(input_file_os_error(partition, "docs", "missing.txt"), 2);
    assert_eq!(input_file_os_error(partition, "extra", "a.txt"), 0);
    assert_eq!(
        call_input_file_err(partition, "unknown", "a.txt", NO_CANCEL).0,
        FactsErrorCode::FactsErrorInvalidArgument
    );
    assert_eq!(
        call_input_file_err(partition, "docs", "../secret.txt", NO_CANCEL).0,
        FactsErrorCode::FactsErrorInvalidArgument
    );

    let mut cancel = MaybeUninit::uninit();
    assert_eq!(
        facts_cancel_create(Some(&mut cancel), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let cancel = assume_init(cancel);
    assert_eq!(
        facts_cancel(cancel, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        call_input_file_err(partition, "docs", "hello.txt", cancel).0,
        FactsErrorCode::FactsErrorCancelled
    );
    assert_eq!(
        facts_cancel_close(cancel, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_cancel(cancel, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidHandle
    );
    assert_eq!(
        facts_partition_close(partition, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);
    free_schema(schema_ptr);
    remove_dir_quietly(&dir);
}

fn verify_row0_file_and_missing(
    page1: &FactsData,
    ids: &FullSchemaIds,
    file_meta: FactsFile,
    full_path: &str,
) {
    let mut file = poisoned_uninit();
    let mut present = poisoned_uninit();
    let code = facts_get_file(
        Some(page1),
        row_at(0),
        ids.p_file,
        Some(&mut file),
        Some(&mut present),
    );
    assert_eq!(code, FactsErrorCode::FactsOk);
    assert!(assume_init(present));
    let file = assume_init(file);
    assert_eq!(read_text(file.folder), "docs");
    assert_eq!(read_text(file.path), "a.bin");
    assert_eq!(read_text(file.full_path), full_path);
    assert_eq!(file.file, file_meta);

    let mut i_val = MaybeUninit::new(42);
    let opt = facts_get_integer(
        Some(page1),
        row_at(1),
        ids.p_opt,
        Some(&mut i_val),
        Some(&mut present),
    );
    assert_eq!(
        (opt, assume_init(present)),
        (FactsErrorCode::FactsOk, false)
    );
    assert_eq!(
        assume_init(i_val),
        42,
        "a missing value sets only `present`"
    );
    let wrong = facts_get_integer(
        Some(page1),
        row_at(0),
        ids.p_text,
        Some(&mut i_val),
        Some(&mut present),
    );
    assert_eq!(wrong, FactsErrorCode::FactsErrorInvalidArgument);
}

fn verify_row0_getters(
    page1: &FactsData,
    ids: &FullSchemaIds,
    hash_a: FactsHash,
    file_meta: FactsFile,
    full_path: &str,
) {
    let mut i_val = poisoned_uninit();
    let mut present = poisoned_uninit();
    assert_eq!(
        facts_get_integer(
            Some(page1),
            row_at(0),
            ids.p_int,
            Some(&mut i_val),
            Some(&mut present)
        ),
        FactsErrorCode::FactsOk
    );
    assert_eq!((assume_init(present), assume_init(i_val)), (true, 10));
    assert_eq!(
        facts_get_integer(
            Some(page1),
            row_at(0),
            ids.p_bool,
            Some(&mut i_val),
            Some(&mut present)
        ),
        FactsErrorCode::FactsOk
    );
    assert_eq!((assume_init(present), assume_init(i_val)), (true, 1));
    let mut ts_val = poisoned_uninit();
    assert_eq!(
        facts_get_timestamp(
            Some(page1),
            row_at(0),
            ids.p_ts,
            Some(&mut ts_val),
            Some(&mut present)
        ),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        (assume_init(present), assume_init(ts_val).ticks),
        (true, 1000)
    );
    let mut text_val = poisoned_uninit();
    assert_eq!(
        facts_get_text(
            Some(page1),
            row_at(0),
            ids.p_text,
            Some(&mut text_val),
            Some(&mut present)
        ),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        (assume_init(present), read_text(assume_init(text_val))),
        (true, "alpha")
    );
    assert_eq!(
        facts_get_text(
            Some(page1),
            row_at(0),
            ids.p_bytes,
            Some(&mut text_val),
            Some(&mut present)
        ),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        (assume_init(present), read_bytes(assume_init(text_val))),
        (true, &[1, 2, 3][..])
    );
    let mut hash_val = poisoned_uninit();
    assert_eq!(
        facts_get_hash(
            Some(page1),
            row_at(0),
            ids.p_hash,
            Some(&mut hash_val),
            Some(&mut present)
        ),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        (assume_init(present), assume_init(hash_val)),
        (true, hash_a)
    );
    assert_eq!(
        facts_get_fingerprint(
            Some(page1),
            row_at(0),
            ids.p_fp,
            Some(&mut text_val),
            Some(&mut present)
        ),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        (assume_init(present), read_bytes(assume_init(text_val))),
        (true, &b"fp1"[..])
    );
    verify_threads_share_full_path(page1, ids.p_file);
    verify_row0_file_and_missing(page1, ids, file_meta, full_path);
}

fn verify_filters(
    engine: FactsEngine,
    partition: FactsPartition,
    ids: &FullSchemaIds,
    hash_b: &FactsHash,
) {
    let mut err = MaybeUninit::uninit();
    let mut filter_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_filter_create(engine, ids.kind, Some(&mut filter_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let filter_ptr = assume_init(filter_ptr);
    let filter = as_mut(filter_ptr);
    assert_eq!(
        facts_filter_and(Some(filter), Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    assert_eq!(
        facts_filter_not(Some(filter), Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    assert_eq!(
        facts_filter_missing(Some(filter), ids.p_int, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    assert_eq!(
        facts_filter_missing(Some(filter), ids.p_opt, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_filter_integer(Some(filter), ids.p_bool, 1, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_filter_and(Some(filter), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_filter_integer(Some(filter), ids.p_int, 10, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_filter_or(Some(filter), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(count_filtered_rows(partition, ids.kind, filter), 2);
    assert_eq!(
        facts_filter_not(Some(filter), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(count_filtered_rows(partition, ids.kind, filter), 1);
    free_filter(filter_ptr);

    let mut combo_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_filter_create(engine, ids.kind, Some(&mut combo_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let combo_ptr = assume_init(combo_ptr);
    let combo = as_mut(combo_ptr);
    assert_eq!(
        facts_filter_timestamp(
            Some(combo),
            ids.p_ts,
            FactsTimestamp { ticks: 2000 },
            Some(&mut err)
        ),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_filter_text(Some(combo), ids.p_text, txt("beta"), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_filter_and(Some(combo), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_filter_hash(Some(combo), ids.p_hash, Some(hash_b), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_filter_and(Some(combo), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_filter_fingerprint(Some(combo), ids.p_fp, txt("fp2"), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_filter_and(Some(combo), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(count_filtered_rows(partition, ids.kind, combo), 1);
    free_filter(combo_ptr);
}

fn build_seed_batch(
    engine: FactsEngine,
    ids: &FullSchemaIds,
    file_meta: &FactsFile,
    hash_a: &FactsHash,
    hash_b: &FactsHash,
    k3_spec: &ItemSpec<'_>,
) -> *mut FactsBatch {
    let mut err = MaybeUninit::uninit();
    let mut batch_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_batch_create(engine, Some(&mut batch_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let batch_ptr = assume_init(batch_ptr);
    let batch = as_mut(batch_ptr);
    assert_eq!(
        facts_batch_add(Some(batch), ids.kind, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_batch_set_integer(Some(batch), ids.p_bool, 2, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    let too_long = [0u8; 33];
    let bad_fp = FactsText {
        data: too_long.as_ptr(),
        length: too_long.len(),
    };
    assert_eq!(
        facts_batch_set_fingerprint(Some(batch), ids.p_fp, bad_fp, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    facts_batch_clear(Some(batch));
    let k1 = ItemSpec {
        key: "k1",
        count: 10,
        ticks: 1000,
        active: true,
        label: "alpha",
        raw: &[1, 2, 3],
        hash: hash_a,
        fp: b"fp1",
        file: file_meta,
        note: Some(99),
    };
    let k2 = ItemSpec {
        key: "k2",
        count: 20,
        ticks: 2000,
        active: false,
        label: "beta",
        raw: &[4, 5],
        hash: hash_b,
        fp: b"fp2",
        file: file_meta,
        note: None,
    };
    add_item(batch, ids, &k1);
    add_item(batch, ids, &k2);
    add_item(batch, ids, k3_spec);
    batch_ptr
}

#[test]
fn end_to_end_batches_changes_filters_queries_and_getters() {
    let dir = temp_dir("end-to-end");
    let docs_dir = dir.join("docs");
    assert!(fs::create_dir_all(&docs_dir).is_ok());
    let file_path = docs_dir.join("a.bin");
    assert!(fs::write(&file_path, b"abc").is_ok());
    let docs_str = docs_dir.to_string_lossy().into_owned();

    let (schema_ptr, ids) = build_full_schema();
    let mut err = MaybeUninit::uninit();
    let (engine, _) = open_engine(
        ":memory:",
        FactsOpenMode::FactsOpenOrCreate,
        as_ref(schema_ptr),
    );
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let folders = [txt(&docs_str), empty_txt()];
    let partition = open_partition(
        engine,
        "main",
        &folders,
        FactsPartitionMode::FactsPartitionOpenOrCreate,
    );

    let mut file_meta = MaybeUninit::uninit();
    let file_code = facts_input_file(
        partition,
        txt("docs"),
        txt("a.bin"),
        true,
        NO_CANCEL,
        Some(&mut file_meta),
        Some(&mut err),
    );
    assert_eq!(file_code, FactsErrorCode::FactsOk);
    let file_meta = assume_init(file_meta);
    let hash_a = hash_str("secret-a");
    let hash_b = hash_str("secret-b");
    let k3_spec = ItemSpec {
        key: "k3",
        count: 30,
        ticks: 3000,
        active: true,
        label: "gamma",
        raw: &[6],
        hash: &hash_a,
        fp: b"fp3",
        file: &file_meta,
        note: None,
    };

    let batch_ptr = build_seed_batch(engine, &ids, &file_meta, &hash_a, &hash_b, &k3_spec);
    save_with_cancel_retry(partition, as_ref(batch_ptr));
    free_batch(batch_ptr);

    verify_pagination_and_getters(
        partition,
        &ids,
        hash_a,
        file_meta,
        &file_path.to_string_lossy(),
    );
    verify_filters(engine, partition, &ids, &hash_b);
    verify_retract_and_rescan(engine, partition, &ids, &k3_spec);

    assert_eq!(
        facts_partition_close(partition, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);
    free_schema(schema_ptr);
    remove_dir_quietly(&dir);
}

fn save_with_cancel_retry(partition: FactsPartition, batch: &FactsBatch) {
    let mut err = MaybeUninit::uninit();
    let mut cs_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_change_set_create(partition, Some(&mut cs_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let cs_ptr = assume_init(cs_ptr);
    let cs = as_mut(cs_ptr);
    assert_eq!(
        facts_change_set_record(Some(cs), Some(batch), txt("initial"), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let mut cancel = MaybeUninit::uninit();
    assert_eq!(
        facts_cancel_create(Some(&mut cancel), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let cancel = assume_init(cancel);
    assert_eq!(
        facts_cancel(cancel, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let mut counts = MaybeUninit::uninit();
    assert_eq!(
        facts_change_set_save(Some(cs), cancel, Some(&mut counts), Some(&mut err)),
        FactsErrorCode::FactsErrorCancelled
    );
    assert_eq!(
        facts_cancel_close(cancel, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_change_set_save(Some(cs), NO_CANCEL, Some(&mut counts), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let saved = assume_init(counts);
    assert_eq!((saved.added, saved.changed, saved.retracted), (3, 0, 0));
    assert_eq!(
        facts_change_set_save(Some(cs), NO_CANCEL, Some(&mut counts), Some(&mut err)),
        FactsErrorCode::FactsErrorAlreadySaved
    );
    assert_eq!(
        facts_change_set_record(Some(cs), Some(batch), empty_txt(), Some(&mut err)),
        FactsErrorCode::FactsErrorAlreadySaved
    );
    free_change_set(cs_ptr);
}

fn verify_pagination_and_getters(
    partition: FactsPartition,
    ids: &FullSchemaIds,
    hash_a: FactsHash,
    file_meta: FactsFile,
    full_path: &str,
) {
    let mut err = MaybeUninit::uninit();
    let mut query = MaybeUninit::uninit();
    assert_eq!(
        facts_query_current(partition, ids.kind, None, Some(&mut query), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let query: FactsQuery = assume_init(query);
    let mut page1_ptr = poisoned_uninit();
    assert_eq!(
        facts_query_next(query, 2, NO_CANCEL, Some(&mut page1_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let page1_ptr = assume_init(page1_ptr);
    let page1 = as_ref(page1_ptr);
    let mut row_count = poisoned_uninit();
    assert_eq!(
        facts_row_count(Some(page1), 0, Some(&mut row_count)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(assume_init(row_count), 2);
    assert_eq!(
        facts_row_count(Some(page1), 1, Some(&mut row_count)),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    verify_row0_getters(page1, ids, hash_a, file_meta, full_path);
    free_data(page1_ptr);

    let mut page2_ptr = poisoned_uninit();
    assert_eq!(
        facts_query_next(query, 2, NO_CANCEL, Some(&mut page2_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let page2_ptr = assume_init(page2_ptr);
    assert_eq!(
        facts_row_count(Some(as_ref(page2_ptr)), 0, Some(&mut row_count)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(assume_init(row_count), 1);
    free_data(page2_ptr);

    let mut page3_ptr = MaybeUninit::new(page2_ptr);
    assert_eq!(
        facts_query_next(query, 2, NO_CANCEL, Some(&mut page3_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert!(assume_init(page3_ptr).is_null());
    assert_eq!(
        facts_query_close(query, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
}

fn verify_retract_and_rescan(
    engine: FactsEngine,
    partition: FactsPartition,
    ids: &FullSchemaIds,
    k3_spec: &ItemSpec<'_>,
) {
    let mut err = MaybeUninit::uninit();
    let mut ret_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_batch_create(engine, Some(&mut ret_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let ret_ptr = assume_init(ret_ptr);
    let ret = as_mut(ret_ptr);
    assert_eq!(
        facts_batch_add(Some(ret), ids.kind, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_batch_set_text(Some(ret), ids.p_key, txt("k1"), Some(&mut err)),
        FactsErrorCode::FactsOk
    );

    let mut rescan_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_batch_create(engine, Some(&mut rescan_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let rescan_ptr = assume_init(rescan_ptr);
    let rescan = as_mut(rescan_ptr);
    add_item(rescan, ids, k3_spec);

    let mut cs_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_change_set_create(partition, Some(&mut cs_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let cs_ptr = assume_init(cs_ptr);
    let cs = as_mut(cs_ptr);
    assert_eq!(
        facts_change_set_retract(Some(cs), Some(ret), txt("drop"), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_change_set_rescan(
            Some(cs),
            ids.kind,
            Some(rescan),
            txt("rescan"),
            Some(&mut err)
        ),
        FactsErrorCode::FactsOk
    );
    let mut counts = MaybeUninit::uninit();
    assert_eq!(
        facts_change_set_save(Some(cs), NO_CANCEL, Some(&mut counts), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let counts = assume_init(counts);
    assert_eq!((counts.retracted, counts.unchanged), (2, 1));
    free_change_set(cs_ptr);
    free_batch(rescan_ptr);
    free_batch(ret_ptr);
}

#[test]
fn invalid_numeric_enum_inputs_return_invalid_argument() {
    let mut err = MaybeUninit::uninit();
    let mut schema_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_schema_create(Some(&mut schema_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let schema_ptr = assume_init(schema_ptr);
    let schema = as_mut(schema_ptr);
    let mut kind = MaybeUninit::uninit();
    assert_eq!(
        facts_schema_add_kind(Some(schema), txt("item"), Some(&mut kind), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let k = assume_init(kind);
    let mut prop = MaybeUninit::uninit();
    for bad_type in [MaybeUninit::zeroed(), unknown_enum()] {
        assert_eq!(
            facts_schema_add_property(
                Some(schema),
                k,
                Some(&FactsPropertyDeclaration {
                    name: txt("bad_type"),
                    r#type: bad_type,
                    keep: MaybeUninit::new(FactsKeep::FactsKeepValue),
                    flags: 0
                }),
                Some(&mut prop),
                Some(&mut err),
            ),
            FactsErrorCode::FactsErrorInvalidArgument
        );
    }
    assert_eq!(
        facts_schema_add_property(
            Some(schema),
            k,
            Some(&FactsPropertyDeclaration {
                name: txt("bad_keep"),
                r#type: MaybeUninit::new(FactsType::FactsText),
                keep: unknown_enum(),
                flags: 0
            }),
            Some(&mut prop),
            Some(&mut err),
        ),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    let _ = add_prop(
        schema,
        k,
        "id",
        FactsType::FactsText,
        FactsKeep::FactsKeepValue,
        KEY,
    );
    let _ = add_prop(
        schema,
        FACTS_PARTITION_KEY,
        "tenant",
        FactsType::FactsText,
        FactsKeep::FactsKeepValue,
        KEY,
    );

    let mut engine_out = MaybeUninit::uninit();
    let mut needs_migrate = MaybeUninit::uninit();
    assert_eq!(
        facts_open(
            Some(&FactsOpenOptions {
                mode: unknown_enum(),
                ..open_options(":memory:")
            }),
            Some(schema),
            Some(&mut engine_out),
            Some(&mut needs_migrate),
            Some(&mut err),
        ),
        FactsErrorCode::FactsErrorInvalidArgument
    );

    let (engine, _) = open_engine(":memory:", FactsOpenMode::FactsOpenOrCreate, schema);
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let key_ptr = make_partition_key_batch(engine, "p");
    let mut p_out = MaybeUninit::uninit();
    // SAFETY: there are no folders.
    let bad_part = unsafe {
        facts_partition_open(
            engine,
            Some(as_ref(key_ptr)),
            unknown_enum(),
            NO_FOLDERS,
            Some(&mut p_out),
            Some(&mut err),
        )
    };
    assert_eq!(bad_part, FactsErrorCode::FactsErrorInvalidArgument);
    free_batch(key_ptr);
    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);
    free_schema(schema_ptr);
}

fn full_path_address(data: &FactsData, property: FactsPropertyId, row: u32) -> usize {
    let mut file = poisoned_uninit::<FactsFileValue>();
    let mut present = poisoned_uninit();
    let code = facts_get_file(
        Some(data),
        row_at(row),
        property,
        Some(&mut file),
        Some(&mut present),
    );
    assert_eq!(
        (code, assume_init(present)),
        (FactsErrorCode::FactsOk, true)
    );
    assume_init(file).full_path.data.addr()
}

fn verify_threads_share_full_path(data: &FactsData, property: FactsPropertyId) {
    let addresses: Vec<usize> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| full_path_address(data, property, 0)))
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().expect("a reading thread panicked"))
            .collect()
    });
    let expected = full_path_address(data, property, 0);
    assert_eq!(addresses, [expected; 4]);
}

#[inline(never)]
fn fetch_fingerprint_slice(data: &FactsData, property: FactsPropertyId, row: u32) -> FactsText {
    let mut text = poisoned_uninit();
    let mut present = poisoned_uninit();
    let code = facts_get_fingerprint(
        Some(data),
        row_at(row),
        property,
        Some(&mut text),
        Some(&mut present),
    );
    assert_eq!(code, FactsErrorCode::FactsOk);
    assert!(assume_init(present));
    assume_init(text)
}

#[inline(never)]
fn clobber_stack() {
    let buf = [0xEEu8; 4096];
    let _ = std::hint::black_box(&buf);
}

fn seed_single_item(
    engine: FactsEngine,
    partition: FactsPartition,
    ids: &FullSchemaIds,
    items: &[(&str, &[u8])],
) {
    let mut err = MaybeUninit::uninit();
    let file_meta = FactsFile {
        size: 1,
        modified_at: FactsTimestamp { ticks: 1 },
        hash: hash_str("f"),
    };
    let h = hash_str("h");
    let mut batch_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_batch_create(engine, Some(&mut batch_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let batch_ptr = assume_init(batch_ptr);
    let batch = as_mut(batch_ptr);
    for (key, fp) in items {
        add_item(
            batch,
            ids,
            &ItemSpec {
                key,
                count: 1,
                ticks: 1,
                active: true,
                label: "a",
                raw: &[1],
                hash: &h,
                fp,
                file: &file_meta,
                note: None,
            },
        );
    }
    let mut cs_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_change_set_create(partition, Some(&mut cs_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let cs_ptr = assume_init(cs_ptr);
    let cs = as_mut(cs_ptr);
    assert_eq!(
        facts_change_set_record(Some(cs), Some(batch), empty_txt(), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let mut counts = MaybeUninit::uninit();
    assert_eq!(
        facts_change_set_save(Some(cs), NO_CANCEL, Some(&mut counts), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    free_change_set(cs_ptr);
    free_batch(batch_ptr);
}

/// Reads the first page of the current facts of `kind`.
fn first_page(partition: FactsPartition, kind: FactsKindId) -> *mut FactsData {
    let mut err = MaybeUninit::uninit();
    let mut query = MaybeUninit::uninit();
    assert_eq!(
        facts_query_current(partition, kind, None, Some(&mut query), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let query: FactsQuery = assume_init(query);
    let mut data_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_query_next(query, 10, NO_CANCEL, Some(&mut data_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_query_close(query, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assume_init(data_ptr)
}

/// The codes of `facts_row_count` and of every getter, each for a property it can read.
fn read_everything(data: &FactsData, ids: &FullSchemaIds) -> [FactsErrorCode; 7] {
    let mut present = MaybeUninit::uninit();
    let mut text = MaybeUninit::uninit();
    [
        facts_row_count(Some(data), 0, Some(&mut MaybeUninit::uninit())),
        facts_get_integer(
            Some(data),
            row_at(0),
            ids.p_int,
            Some(&mut MaybeUninit::uninit()),
            Some(&mut present),
        ),
        facts_get_timestamp(
            Some(data),
            row_at(0),
            ids.p_ts,
            Some(&mut MaybeUninit::uninit()),
            Some(&mut present),
        ),
        facts_get_text(
            Some(data),
            row_at(0),
            ids.p_key,
            Some(&mut text),
            Some(&mut present),
        ),
        facts_get_hash(
            Some(data),
            row_at(0),
            ids.p_hash,
            Some(&mut MaybeUninit::uninit()),
            Some(&mut present),
        ),
        facts_get_fingerprint(
            Some(data),
            row_at(0),
            ids.p_fp,
            Some(&mut text),
            Some(&mut present),
        ),
        facts_get_file(
            Some(data),
            row_at(0),
            ids.p_file,
            Some(&mut MaybeUninit::uninit()),
            Some(&mut present),
        ),
    ]
}

#[test]
fn data_cannot_be_read_after_its_engine_was_closed() {
    let mut err = MaybeUninit::uninit();
    let (schema_ptr, ids) = build_full_schema();
    let (engine, _) = open_engine(
        ":memory:",
        FactsOpenMode::FactsOpenOrCreate,
        as_ref(schema_ptr),
    );
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let partition = open_partition(
        engine,
        "closed",
        &[empty_txt(), empty_txt()],
        FactsPartitionMode::FactsPartitionCreate,
    );
    seed_single_item(engine, partition, &ids, &[("key", b"fingerprint")]);
    let data_ptr = first_page(partition, ids.kind);
    let data = as_ref(data_ptr);
    let freed_early = first_page(partition, ids.kind);

    let refused = [
        facts_get_manual_entry(Some(data), 0, Some(&mut MaybeUninit::uninit())),
        facts_get_outdated_manual_entry(Some(data), 0, Some(&mut MaybeUninit::uninit())),
        facts_get_collision(Some(data), 0, Some(&mut MaybeUninit::uninit())),
        facts_get_candidate(Some(data), 0, 0, Some(&mut MaybeUninit::uninit())),
    ];
    // These rows are only current facts.
    assert_eq!(refused, [FactsErrorCode::FactsErrorInvalidArgument; 4]);

    assert_eq!(
        facts_partition_close(partition, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(read_everything(data, &ids), [FactsErrorCode::FactsOk; 7]);
    let fingerprint = fetch_fingerprint_slice(data, ids.p_fp, 0);
    free_data(freed_early);

    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);
    assert_eq!(
        read_everything(data, &ids),
        [FactsErrorCode::FactsErrorInvalidHandle; 7]
    );
    // A pointer from before stays valid until the data is freed.
    assert_eq!(read_bytes(fingerprint), b"fingerprint");
    free_data(data_ptr);
    free_schema(schema_ptr);
}

#[test]
fn get_fingerprint_returns_stable_heap_slice() {
    let mut err = MaybeUninit::uninit();
    let (schema_ptr, ids) = build_full_schema();
    let (engine, _) = open_engine(
        ":memory:",
        FactsOpenMode::FactsOpenOrCreate,
        as_ref(schema_ptr),
    );
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let folders = [empty_txt(), empty_txt()];
    let partition = open_partition(
        engine,
        "fp",
        &folders,
        FactsPartitionMode::FactsPartitionCreate,
    );

    let short_fp = b"short-fp";
    let full_fp = [0x5Au8; 32];
    seed_single_item(
        engine,
        partition,
        &ids,
        &[("short", short_fp), ("full", &full_fp)],
    );

    let data_ptr = first_page(partition, ids.kind);
    let data = as_ref(data_ptr);

    let s0_a = fetch_fingerprint_slice(data, ids.p_fp, 0);
    let s1_a = fetch_fingerprint_slice(data, ids.p_fp, 1);
    clobber_stack();
    assert_eq!(read_bytes(s0_a), short_fp);
    assert_eq!(read_bytes(s1_a), &full_fp[..]);

    let s0_b = fetch_fingerprint_slice(data, ids.p_fp, 0);
    let s1_b = fetch_fingerprint_slice(data, ids.p_fp, 1);
    assert_eq!(s0_a.data, s0_b.data);
    assert_eq!(s1_a.data, s1_b.data);

    free_data(data_ptr);
    assert_eq!(
        facts_partition_close(partition, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);
    free_schema(schema_ptr);
}

fn prepare_unsaved_change_set(
    engine: FactsEngine,
    partition: FactsPartition,
    ids: &FullSchemaIds,
) -> *mut FactsChangeSet {
    let mut err = MaybeUninit::uninit();
    let mut cs_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_change_set_create(partition, Some(&mut cs_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let cs_ptr = assume_init(cs_ptr);
    let cs = as_mut(cs_ptr);
    let mut batch_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_batch_create(engine, Some(&mut batch_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let batch_ptr = assume_init(batch_ptr);
    let file_meta = FactsFile {
        size: 1,
        modified_at: FactsTimestamp { ticks: 1 },
        hash: hash_str("f"),
    };
    let h = hash_str("h");
    add_item(
        as_mut(batch_ptr),
        ids,
        &ItemSpec {
            key: "k",
            count: 1,
            ticks: 1,
            active: true,
            label: "a",
            raw: &[1],
            hash: &h,
            fp: b"fp",
            file: &file_meta,
            note: None,
        },
    );
    assert_eq!(
        facts_change_set_record(
            Some(cs),
            Some(as_ref(batch_ptr)),
            empty_txt(),
            Some(&mut err)
        ),
        FactsErrorCode::FactsOk
    );
    free_batch(batch_ptr);
    cs_ptr
}

#[test]
fn close_releases_engine_even_with_live_change_set() {
    let dir = temp_dir("close-live-cs");
    let db_path = dir.join("facts.db").to_string_lossy().into_owned();
    let (schema_ptr, ids) = build_full_schema();
    let mut err = MaybeUninit::uninit();

    let (engine, _) = open_engine(
        &db_path,
        FactsOpenMode::FactsOpenOrCreate,
        as_ref(schema_ptr),
    );
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let folders = [empty_txt(), empty_txt()];
    let partition = open_partition(
        engine,
        "live",
        &folders,
        FactsPartitionMode::FactsPartitionCreate,
    );
    let cs_ptr = prepare_unsaved_change_set(engine, partition, &ids);
    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);

    // Another engine can immediately open and write the database file.
    let (reopened, needs_migrate) = open_engine(
        &db_path,
        FactsOpenMode::FactsOpenExisting,
        as_ref(schema_ptr),
    );
    assert!(!needs_migrate);
    let p2 = open_partition(
        reopened,
        "live",
        &folders,
        FactsPartitionMode::FactsPartitionOpen,
    );
    let reopened_cs_ptr = prepare_unsaved_change_set(reopened, p2, &ids);
    let mut counts = MaybeUninit::uninit();
    assert_eq!(
        facts_change_set_save(
            Some(as_mut(reopened_cs_ptr)),
            NO_CANCEL,
            Some(&mut counts),
            Some(&mut err)
        ),
        FactsErrorCode::FactsOk
    );
    free_change_set(reopened_cs_ptr);
    assert_eq!(
        facts_close(reopened, Some(&mut err)),
        FactsErrorCode::FactsOk
    );

    // Freeing the old change set after its engine was closed succeeds cleanly.
    free_change_set(cs_ptr);
    free_schema(schema_ptr);
    remove_dir_quietly(&dir);
}

fn try_open(
    options: Option<&FactsOpenOptions>,
    schema: &FactsSchema,
) -> Result<(FactsEngine, bool), (FactsErrorCode, Box<FactsError>)> {
    let mut err = poisoned_uninit();
    let mut engine = poisoned_uninit();
    let mut needs_migrate = poisoned_uninit();
    let code = facts_open(
        options,
        Some(schema),
        Some(&mut engine),
        Some(&mut needs_migrate),
        Some(&mut err),
    );
    if code == FactsErrorCode::FactsOk {
        Ok((assume_init(engine), assume_init(needs_migrate)))
    } else {
        Err((code, Box::new(assume_init(err))))
    }
}

#[test]
fn open_refuses_invalid_options_without_creating_the_file() {
    let dir = temp_dir("open-options");
    let path = dir.join("facts.db");
    let path_str = path.to_string_lossy().into_owned();
    let (schema_ptr, _) = build_full_schema();
    let schema = as_ref(schema_ptr);

    let options = open_options(&path_str);
    let invalid_utf8 = [0xFFu8];
    let bad_utf8 = FactsText {
        data: invalid_utf8.as_ptr(),
        length: invalid_utf8.len(),
    };
    let bad_mode_options = FactsOpenOptions {
        mode: unknown_enum(),
        ..options
    };
    // Formatting and copying options with an unknown enum number must not create a Rust enum.
    let copied_bad_mode = bad_mode_options;
    assert!(format!("{copied_bad_mode:?}").contains("FactsOpenOptions"));

    let refused = [
        (None, "`options` is NULL"),
        (
            Some(FactsOpenOptions {
                path: empty_txt(),
                ..options
            }),
            "`path` must not be empty",
        ),
        (Some(copied_bad_mode), "Unknown `mode` value"),
        (
            Some(FactsOpenOptions {
                vfs: FactsText {
                    data: null(),
                    length: 3,
                },
                ..options
            }),
            "`vfs.data` is NULL",
        ),
        (
            Some(FactsOpenOptions {
                vfs: bad_utf8,
                ..options
            }),
            "`vfs` is not valid UTF-8",
        ),
        (
            Some(FactsOpenOptions {
                vfs: txt("mem\0db"),
                ..options
            }),
            "`vfs` must not contain NUL bytes",
        ),
        (
            Some(FactsOpenOptions {
                password: bad_utf8,
                ..options
            }),
            "`password` is not valid UTF-8",
        ),
        (
            Some(FactsOpenOptions {
                busy_timeout_ms: 1 << 31,
                ..options
            }),
            "`busy_timeout_ms` is out of range",
        ),
    ];
    for (options, message) in refused {
        let Err((code, err)) = try_open(options.as_ref(), schema) else {
            panic!("opened in spite of: {message}");
        };
        assert_eq!(code, FactsErrorCode::FactsErrorInvalidArgument);
        assert_eq!(read_text(err.message), message);
        assert!(!path.exists());
    }

    let unknown_vfs = FactsOpenOptions {
        vfs: txt("missing-vfs"),
        ..options
    };
    let Err((code, err)) = try_open(Some(&unknown_vfs), schema) else {
        panic!("opened with an unknown VFS");
    };
    assert_eq!(code, FactsErrorCode::FactsErrorDatabase);
    assert!(read_detail(&err).contains("missing-vfs"));
    assert!(!path.exists());

    free_schema(schema_ptr);
    remove_dir_quietly(&dir);
}

#[test]
fn open_needs_only_a_path_and_uses_the_given_vfs() {
    let dir = temp_dir("open-vfs");
    let path = dir.join("facts.db");
    let path_str = path.to_string_lossy().into_owned();
    let (schema_ptr, _) = build_full_schema();
    let mut err = MaybeUninit::uninit();

    let default_vfs = open_options(&path_str);
    let empty_non_null_vfs = FactsOpenOptions {
        vfs: txt(""),
        busy_timeout_ms: i32::MAX.unsigned_abs(),
        ..default_vfs
    };
    // Keeps the database in memory.
    let memdb = FactsOpenOptions {
        vfs: txt("memdb"),
        ..default_vfs
    };
    for (options, creates_file) in [(memdb, false), (empty_non_null_vfs, true)] {
        let Ok((engine, needs_migrate)) = try_open(Some(&options), as_ref(schema_ptr)) else {
            panic!("could not open the database");
        };
        assert!(needs_migrate);
        assert_eq!(
            facts_migrate(engine, Some(&mut err)),
            FactsErrorCode::FactsOk
        );
        assert_eq!(path.exists(), creates_file);
        assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);
    }

    free_schema(schema_ptr);
    remove_dir_quietly(&dir);
}

#[test]
fn open_validates_password_and_schema_before_creating_file() {
    let dir = temp_dir("open-prevalidate");
    let pw_path = dir.join("pw.db");
    let pw_str = pw_path.to_string_lossy().into_owned();
    let (schema_ptr, _) = build_full_schema();
    let mut err = MaybeUninit::uninit();
    let mut engine = MaybeUninit::uninit();
    let mut needs_migrate = MaybeUninit::uninit();
    let pw_code = facts_open(
        Some(&FactsOpenOptions {
            password: txt("secret"),
            ..open_options(&pw_str)
        }),
        Some(as_ref(schema_ptr)),
        Some(&mut engine),
        Some(&mut needs_migrate),
        Some(&mut err),
    );
    assert_eq!(pw_code, FactsErrorCode::FactsErrorInvalidArgument);
    assert!(!pw_path.exists());
    free_schema(schema_ptr);

    // Schema with a keyless kind must fail before creating the DB file.
    let bad_path = dir.join("bad_schema.db");
    let bad_str = bad_path.to_string_lossy().into_owned();
    let mut bad_schema_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_schema_create(Some(&mut bad_schema_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let bad_schema_ptr = assume_init(bad_schema_ptr);
    let mut k = MaybeUninit::uninit();
    assert_eq!(
        facts_schema_add_kind(
            Some(as_mut(bad_schema_ptr)),
            txt("keyless"),
            Some(&mut k),
            Some(&mut err),
        ),
        FactsErrorCode::FactsOk
    );
    let bad_code = facts_open(
        Some(&open_options(&bad_str)),
        Some(as_ref(bad_schema_ptr)),
        Some(&mut engine),
        Some(&mut needs_migrate),
        Some(&mut err),
    );
    assert_eq!(bad_code, FactsErrorCode::FactsErrorInvalidDeclaration);
    assert!(!bad_path.exists());
    free_schema(bad_schema_ptr);
    remove_dir_quietly(&dir);
}

#[test]
fn input_file_and_batch_set_file_validation() {
    let dir = temp_dir("file-validation");
    let docs_dir = dir.join("docs");
    let sub_dir = docs_dir.join("sub");
    assert!(fs::create_dir_all(&sub_dir).is_ok());
    let outside_file = dir.join("outside.txt");
    assert!(fs::write(&outside_file, b"secret").is_ok());
    let docs_str = docs_dir.to_string_lossy().into_owned();

    #[cfg(unix)]
    {
        let link_path = docs_dir.join("escape.txt");
        assert!(std::os::unix::fs::symlink(&outside_file, link_path).is_ok());
    }

    let (schema_ptr, ids) = build_full_schema();
    let mut err = MaybeUninit::uninit();
    let (engine, _) = open_engine(
        ":memory:",
        FactsOpenMode::FactsOpenOrCreate,
        as_ref(schema_ptr),
    );
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let folders = [txt(&docs_str), empty_txt()];
    let partition = open_partition(
        engine,
        "val",
        &folders,
        FactsPartitionMode::FactsPartitionCreate,
    );

    // NUL byte in relative path is rejected.
    assert_eq!(
        call_input_file_err(partition, "docs", "a\0b.txt", NO_CANCEL).0,
        FactsErrorCode::FactsErrorInvalidArgument
    );
    // Directory passed to facts_input_file is rejected.
    assert_eq!(
        call_input_file_err(partition, "docs", "sub", NO_CANCEL).0,
        FactsErrorCode::FactsErrorInputFile
    );
    // Symlink escaping root is rejected.
    #[cfg(unix)]
    assert_eq!(
        call_input_file_err(partition, "docs", "escape.txt", NO_CANCEL).0,
        FactsErrorCode::FactsErrorInputFile
    );

    verify_batch_set_file_validation(engine, &ids);
    verify_setters_name_the_property(engine, &ids);

    assert_eq!(
        facts_partition_close(partition, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);
    free_schema(schema_ptr);
    remove_dir_quietly(&dir);
}

fn verify_batch_set_file_validation(engine: FactsEngine, ids: &FullSchemaIds) {
    let mut err = MaybeUninit::uninit();
    let mut batch_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_batch_create(engine, Some(&mut batch_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let batch_ptr = assume_init(batch_ptr);
    let batch = as_mut(batch_ptr);
    assert_eq!(
        facts_batch_add(Some(batch), ids.kind, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let good_meta = FactsFile {
        size: 10,
        modified_at: FactsTimestamp { ticks: 1 },
        hash: hash_str("x"),
    };
    let neg_meta = FactsFile {
        size: -1,
        modified_at: FactsTimestamp { ticks: 1 },
        hash: hash_str("x"),
    };
    assert_eq!(
        facts_batch_set_file(
            Some(batch),
            ids.p_file,
            txt("docs"),
            txt("ok.txt"),
            Some(&neg_meta),
            Some(&mut err)
        ),
        FactsErrorCode::FactsErrorInvalidValue
    );
    assert_eq!(
        facts_batch_set_file(
            Some(batch),
            ids.p_file,
            txt("docs"),
            txt("../bad.txt"),
            Some(&good_meta),
            Some(&mut err)
        ),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    assert_eq!(
        facts_batch_set_file(
            Some(batch),
            ids.p_file,
            txt("docs"),
            txt("bad\0.txt"),
            Some(&good_meta),
            Some(&mut err)
        ),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    assert_eq!(
        facts_batch_set_file(
            Some(batch),
            ids.p_file,
            txt("undeclared"),
            txt("ok.txt"),
            Some(&good_meta),
            Some(&mut err)
        ),
        FactsErrorCode::FactsErrorInvalidValue
    );
    free_batch(batch_ptr);
}

/// Checks that `code` is an invalid argument and that `error` says `message` about `detail`.
fn assert_refused(
    code: FactsErrorCode,
    error: &MaybeUninit<FactsError>,
    message: &str,
    detail: &str,
) {
    assert_eq!(code, FactsErrorCode::FactsErrorInvalidArgument);
    // SAFETY: a call that fails sets the error.
    let error = unsafe { error.assume_init_ref() };
    assert_eq!(read_text(error.message), message);
    assert_eq!(read_detail(error), detail);
}

fn verify_setters_name_the_property(engine: FactsEngine, ids: &FullSchemaIds) {
    let mut err = MaybeUninit::uninit();
    let mut batch_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_batch_create(engine, Some(&mut batch_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let batch_ptr = assume_init(batch_ptr);
    let batch = as_mut(batch_ptr);
    assert_eq!(
        facts_batch_add(Some(batch), ids.kind, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let code = facts_batch_set_text(Some(batch), ids.p_int, txt("one"), Some(&mut err));
    let detail = format!("property {}", ids.p_int.number);
    assert_refused(code, &err, "Property is not text or bytes", &detail);
    let code = facts_batch_set_integer(
        Some(batch),
        FactsPropertyId { number: 99 },
        1,
        Some(&mut err),
    );
    assert_refused(code, &err, "Property index is out of range", "property 99");
    let code = facts_batch_set_hash(Some(batch), ids.p_int, Some(&hash_str("x")), Some(&mut err));
    let detail = format!(
        "value does not match property {} (Integer, Value)",
        ids.p_int.number
    );
    assert_refused(code, &err, "The batch refused the row or value", &detail);
    free_batch(batch_ptr);

    let mut filter_ptr = MaybeUninit::uninit();
    assert_eq!(
        facts_filter_create(engine, ids.kind, Some(&mut filter_ptr), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let filter_ptr = assume_init(filter_ptr);
    let filter = as_mut(filter_ptr);
    let code = facts_filter_text(Some(filter), ids.p_int, txt("one"), Some(&mut err));
    let detail = format!("property {}", ids.p_int.number);
    assert_refused(code, &err, "Property is not text or bytes", &detail);
    free_filter(filter_ptr);
}

#[test]
fn engine_panic_poisons_handle() {
    let dir = temp_dir("poison-close");
    let db_path = dir.join("facts.db").to_string_lossy().into_owned();
    let (schema_ptr, ids) = build_full_schema();
    let mut err = poisoned_uninit();
    let (engine, _) = open_engine(
        &db_path,
        FactsOpenMode::FactsOpenOrCreate,
        as_ref(schema_ptr),
    );
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let folders = [empty_txt(), empty_txt()];
    let partition = open_partition(
        engine,
        "poison",
        &folders,
        FactsPartitionMode::FactsPartitionCreate,
    );
    let mut query = poisoned_uninit();
    assert_eq!(
        facts_query_current(partition, ids.kind, None, Some(&mut query), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let query = assume_init(query);

    let handle = crate::handles::get_engine(engine);
    assert!(handle.is_ok());
    let Ok(handle) = handle else {
        return;
    };
    // Panic while holding the state mutex so both `handle.poisoned` AND `handle.state` are poisoned.
    let panicked = crate::guard::catch(|| {
        crate::guard::call_engine(&handle, || -> Result<(), crate::error::Failure> {
            let _state = crate::handles::lock(&handle.state)?;
            panic!("boom");
        })
    });
    assert!(panicked.is_err());

    // Non-close operations must fail with FACTS_ERROR_INTERNAL.
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsErrorInternal
    );

    // Closing the engine must still succeed, releasing child handles and the DB file.
    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);

    // Subsequent calls on the engine and its former children must fail with FACTS_ERROR_INVALID_HANDLE.
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidHandle
    );
    assert_eq!(
        facts_close(engine, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidHandle
    );
    assert_eq!(
        facts_partition_close(partition, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidHandle
    );
    assert_eq!(
        facts_query_close(query, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidHandle
    );

    // The database file must be released and immediately reopenable.
    let (reopened, needs_migrate) = open_engine(
        &db_path,
        FactsOpenMode::FactsOpenExisting,
        as_ref(schema_ptr),
    );
    assert!(!needs_migrate);
    assert_eq!(
        facts_close(reopened, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    free_schema(schema_ptr);
    remove_dir_quietly(&dir);
}

#[test]
fn close_children_of_poisoned_engine_cleans_up() {
    let (schema_ptr, ids) = build_full_schema();
    let mut err = poisoned_uninit();
    let (engine, _) = open_engine(
        ":memory:",
        FactsOpenMode::FactsOpenOrCreate,
        as_ref(schema_ptr),
    );
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let folders = [empty_txt(), empty_txt()];
    let partition = open_partition(
        engine,
        "poison-child",
        &folders,
        FactsPartitionMode::FactsPartitionCreate,
    );
    let mut query = poisoned_uninit();
    assert_eq!(
        facts_query_current(partition, ids.kind, None, Some(&mut query), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let query = assume_init(query);

    let handle = crate::handles::get_engine(engine);
    assert!(handle.is_ok());
    let Ok(handle) = handle else {
        return;
    };
    let panicked = crate::guard::catch(|| {
        crate::guard::call_engine(&handle, || -> Result<(), crate::error::Failure> {
            let _state = crate::handles::lock(&handle.state)?;
            panic!("boom");
        })
    });
    assert!(panicked.is_err());

    assert_eq!(
        facts_query_close(query, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_query_close(query, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidHandle
    );
    assert_eq!(
        facts_partition_close(partition, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(
        facts_partition_close(partition, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidHandle
    );
    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);
    free_schema(schema_ptr);
}

#[test]
fn skip_locals_init_poisoned_out_buffers_are_written_cleanly() {
    let dir = temp_dir("poisoned-out");
    let docs_dir = dir.join("docs");
    assert!(fs::create_dir_all(&docs_dir).is_ok());
    assert!(fs::write(docs_dir.join("f.txt"), b"hello").is_ok());
    let docs_str = docs_dir.to_string_lossy().into_owned();

    let (schema_ptr, _) = build_full_schema();
    let mut err = poisoned_uninit::<FactsError>();
    let mut engine = poisoned_uninit::<FactsEngine>();
    let mut needs_migrate = poisoned_uninit::<bool>();
    assert_eq!(
        facts_open(
            Some(&open_options(":memory:")),
            Some(as_ref(schema_ptr)),
            Some(&mut engine),
            Some(&mut needs_migrate),
            Some(&mut err),
        ),
        FactsErrorCode::FactsOk
    );
    let engine = assume_init(engine);
    assert!(assume_init(needs_migrate));

    // Trigger an error into a 0xAA-filled FactsError buffer.
    let mut err_fail = poisoned_uninit::<FactsError>();
    let mut bad_kind = poisoned_uninit::<FactsKindId>();
    assert_eq!(
        facts_kind_id(
            engine,
            txt("missing"),
            Some(&mut bad_kind),
            Some(&mut err_fail)
        ),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    let err_val = assume_init(err_fail);
    assert_eq!(err_val.detail_length, 0);
    assert_ne!(read_text(err_val.message), "");

    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let folders = [txt(&docs_str), empty_txt()];
    let partition = open_partition(
        engine,
        "p",
        &folders,
        FactsPartitionMode::FactsPartitionCreate,
    );

    let mut file_out = poisoned_uninit::<FactsFile>();
    assert_eq!(
        facts_input_file(
            partition,
            txt("docs"),
            txt("f.txt"),
            true,
            NO_CANCEL,
            Some(&mut file_out),
            Some(&mut err),
        ),
        FactsErrorCode::FactsOk
    );
    let file_val = assume_init(file_out);
    assert_eq!(file_val.size, 5);
    assert_eq!(file_val.hash, hash_str("hello"));

    // Verify 0xAA-filled FactsHash and pointer-out buffers.
    let mut hash_out = poisoned_uninit::<FactsHash>();
    assert_eq!(
        facts_hash(txt("hello"), Some(&mut hash_out)),
        FactsErrorCode::FactsOk
    );
    assert_eq!(assume_init(hash_out), file_val.hash);

    let mut batch_out = poisoned_uninit::<*mut FactsBatch>();
    assert_eq!(
        facts_batch_create(engine, Some(&mut batch_out), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    free_batch(assume_init(batch_out));

    let mut cs_out = poisoned_uninit::<*mut FactsChangeSet>();
    assert_eq!(
        facts_change_set_create(partition, Some(&mut cs_out), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    free_change_set(assume_init(cs_out));

    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);
    free_schema(schema_ptr);
    remove_dir_quietly(&dir);
}

#[test]
fn nul_paths_and_unsafe_relative_paths_are_rejected() {
    let (schema_ptr, _) = build_full_schema();
    let mut err = poisoned_uninit();
    let mut engine_out = poisoned_uninit();
    let mut needs_migrate = poisoned_uninit();
    assert_eq!(
        facts_open(
            Some(&open_options("bad\0path.db")),
            Some(as_ref(schema_ptr)),
            Some(&mut engine_out),
            Some(&mut needs_migrate),
            Some(&mut err),
        ),
        FactsErrorCode::FactsErrorInvalidArgument
    );

    let (engine, _) = open_engine(
        ":memory:",
        FactsOpenMode::FactsOpenOrCreate,
        as_ref(schema_ptr),
    );
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let key_ptr = make_partition_key_batch(engine, "nul");
    let bad_folders = [txt("root\0dir"), empty_txt()];
    let mut part_out = poisoned_uninit();
    // SAFETY: `bad_folders` has 2 valid entries.
    let part_code = unsafe {
        facts_partition_open(
            engine,
            Some(as_ref(key_ptr)),
            MaybeUninit::new(FactsPartitionMode::FactsPartitionCreate),
            texts(&bad_folders),
            Some(&mut part_out),
            Some(&mut err),
        )
    };
    assert_eq!(part_code, FactsErrorCode::FactsErrorInvalidArgument);
    free_batch(key_ptr);
    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);
    free_schema(schema_ptr);

    for bad in [
        "", "a\0b", "a\\b", "a\\..\\b", "/", "/a", "a/", "a//b", ".", "..", "a/./b", "a/../b",
        "C:foo", "C:/foo", "c:\\bar",
    ] {
        assert!(
            crate::files::validate_relative_path(bad).is_err(),
            "expected '{bad}' to be rejected"
        );
    }
    for ok in ["a.txt", "sub/a.txt", "a/.hidden", "a/b..c/d"] {
        assert!(
            crate::files::validate_relative_path(ok).is_ok(),
            "expected '{ok}' to be accepted"
        );
    }
}

fn seed_one_item_and_query(
    engine: FactsEngine,
    partition: FactsPartition,
    ids: &FullSchemaIds,
) -> (*mut FactsBatch, *mut FactsData) {
    let mut err = poisoned_uninit();
    let mut batch_out = poisoned_uninit();
    assert_eq!(
        facts_batch_create(engine, Some(&mut batch_out), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let batch = assume_init(batch_out);
    let file = FactsFile {
        size: 1,
        modified_at: FactsTimestamp { ticks: 10 },
        hash: FactsHash { bytes: [2; 32] },
    };
    let hash = FactsHash { bytes: [1; 32] };
    add_item(
        as_mut(batch),
        ids,
        &ItemSpec {
            key: "k1",
            count: 7,
            ticks: 10,
            active: true,
            label: "ok",
            raw: b"bb",
            hash: &hash,
            fp: b"short",
            file: &file,
            note: None,
        },
    );
    let mut cs_out = poisoned_uninit();
    assert_eq!(
        facts_change_set_create(partition, Some(&mut cs_out), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let cs = assume_init(cs_out);
    assert_eq!(
        facts_change_set_record(
            Some(as_mut(cs)),
            Some(as_ref(batch)),
            empty_txt(),
            Some(&mut err),
        ),
        FactsErrorCode::FactsOk
    );
    let mut counts = poisoned_uninit();
    assert_eq!(
        facts_change_set_save(
            Some(as_mut(cs)),
            NO_CANCEL,
            Some(&mut counts),
            Some(&mut err),
        ),
        FactsErrorCode::FactsOk
    );
    free_change_set(cs);

    let mut q_out = poisoned_uninit();
    assert_eq!(
        facts_query_current(partition, ids.kind, None, Some(&mut q_out), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let mut data_out = poisoned_uninit();
    assert_eq!(
        facts_query_next(
            assume_init(q_out),
            10,
            NO_CANCEL,
            Some(&mut data_out),
            Some(&mut err),
        ),
        FactsErrorCode::FactsOk
    );
    (batch, assume_init(data_out))
}

#[test]
fn poisoned_engine_blocks_data_getters_and_change_set_mutations() {
    let (schema_ptr, ids) = build_full_schema();
    let (engine, _) = open_engine(
        ":memory:",
        FactsOpenMode::FactsOpenOrCreate,
        as_ref(schema_ptr),
    );
    let mut err = poisoned_uninit();
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let folders = [empty_txt(), empty_txt()];
    let partition = open_partition(
        engine,
        "p1",
        &folders,
        FactsPartitionMode::FactsPartitionCreate,
    );
    let (batch, data_ptr) = seed_one_item_and_query(engine, partition, &ids);

    let mut cs_out = poisoned_uninit();
    assert_eq!(
        facts_change_set_create(partition, Some(&mut cs_out), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let cs = assume_init(cs_out);

    let engine_handle = crate::handles::get_engine(engine).expect("the engine is open");
    let panicked = crate::guard::catch(|| {
        crate::guard::call_engine(&engine_handle, || -> Result<(), crate::error::Failure> {
            panic!("simulated engine bug")
        })
    });
    assert!(panicked.is_err());

    let mut row_count = poisoned_uninit();
    assert_eq!(
        facts_row_count(Some(as_ref(data_ptr)), 0, Some(&mut row_count)),
        FactsErrorCode::FactsErrorInternal
    );
    let mut int_val = poisoned_uninit();
    let mut present = poisoned_uninit();
    assert_eq!(
        facts_get_integer(
            Some(as_ref(data_ptr)),
            row_at(0),
            ids.p_int,
            Some(&mut int_val),
            Some(&mut present),
        ),
        FactsErrorCode::FactsErrorInternal
    );
    let mut file_out = poisoned_uninit();
    assert_eq!(
        facts_get_file(
            Some(as_ref(data_ptr)),
            row_at(0),
            ids.p_file,
            Some(&mut file_out),
            Some(&mut present),
        ),
        FactsErrorCode::FactsErrorInternal
    );
    let rec = facts_change_set_record(
        Some(as_mut(cs)),
        Some(as_ref(batch)),
        empty_txt(),
        Some(&mut err),
    );
    let ret = facts_change_set_retract(
        Some(as_mut(cs)),
        Some(as_ref(batch)),
        empty_txt(),
        Some(&mut err),
    );
    let res = facts_change_set_rescan(
        Some(as_mut(cs)),
        ids.kind,
        Some(as_ref(batch)),
        empty_txt(),
        Some(&mut err),
    );
    assert_eq!(rec, FactsErrorCode::FactsErrorInternal);
    assert_eq!(ret, FactsErrorCode::FactsErrorInternal);
    assert_eq!(res, FactsErrorCode::FactsErrorInternal);

    free_change_set(cs);
    free_batch(batch);
    free_data(data_ptr);
    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);
    free_schema(schema_ptr);
}

#[test]
fn oversized_text_length_is_rejected() {
    let mut hash_out = poisoned_uninit();
    let byte = 0_u8;
    let huge = FactsText {
        data: &raw const byte,
        length: usize::MAX,
    };
    assert_eq!(
        facts_hash(huge, Some(&mut hash_out)),
        FactsErrorCode::FactsErrorInvalidArgument
    );
}

#[test]
fn input_file_edge_cases_and_password_non_leakage() {
    let mut err = poisoned_uninit();
    let (schema_ptr, _) = build_full_schema();
    let (engine, _) = open_engine(
        ":memory:",
        FactsOpenMode::FactsOpenOrCreate,
        as_ref(schema_ptr),
    );
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let dir = temp_dir("input_edge");
    let dir_str = dir.to_string_lossy().into_owned();
    let folders = [txt(&dir_str), empty_txt()];
    let partition = open_partition(
        engine,
        "p1",
        &folders,
        FactsPartitionMode::FactsPartitionCreate,
    );

    // Unconfigured folder + invalid relative path must fail with INVALID_ARGUMENT, not INPUT_FILE.
    let mut file_out = poisoned_uninit();
    assert_eq!(
        facts_input_file(
            partition,
            txt("extra"),
            txt("../escape.pdf"),
            true,
            NO_CANCEL,
            Some(&mut file_out),
            Some(&mut err),
        ),
        FactsErrorCode::FactsErrorInvalidArgument
    );

    // Empty 0-byte file and large (> 64 KiB) file hash cleanly.
    assert!(fs::write(dir.join("empty.bin"), b"").is_ok());
    assert_eq!(
        facts_input_file(
            partition,
            txt("docs"),
            txt("empty.bin"),
            true,
            NO_CANCEL,
            Some(&mut file_out),
            Some(&mut err),
        ),
        FactsErrorCode::FactsOk
    );
    let empty_meta = assume_init(file_out);
    assert_eq!(empty_meta.size, 0);
    assert_eq!(empty_meta.hash.bytes, facts_core::Hash::of_bytes(b"").0);

    let big_bytes = vec![0xAB_u8; 200_000];
    assert!(fs::write(dir.join("big.bin"), &big_bytes).is_ok());
    assert_eq!(
        facts_input_file(
            partition,
            txt("docs"),
            txt("big.bin"),
            true,
            NO_CANCEL,
            Some(&mut file_out),
            Some(&mut err),
        ),
        FactsErrorCode::FactsOk
    );
    let big_meta = assume_init(file_out);
    assert_eq!(big_meta.size, 200_000);
    assert_eq!(
        big_meta.hash.bytes,
        facts_core::Hash::of_bytes(&big_bytes).0
    );

    // Password text never leaks into error message or detail.
    let mut eng_out = poisoned_uninit();
    let mut nm_out = poisoned_uninit();
    let mut open_err = poisoned_uninit();
    assert_eq!(
        facts_open(
            Some(&FactsOpenOptions {
                password: txt("super-secret-pass-999"),
                ..open_options(":memory:")
            }),
            Some(as_ref(schema_ptr)),
            Some(&mut eng_out),
            Some(&mut nm_out),
            Some(&mut open_err),
        ),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    let err_val = assume_init(open_err);
    assert!(!read_detail(&err_val).contains("super-secret-pass-999"));
    assert!(!read_text(err_val.message).contains("super-secret-pass-999"));

    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);
    free_schema(schema_ptr);
    remove_dir_quietly(&dir);
}

#[test]
fn handle_table_reuses_slots_and_rejects_zero_generation() {
    let mut table = crate::handles::HandleTable::new();
    let id1 = table.insert("first").expect("the table has room");
    assert_eq!(table.get(id1), Some("first"));
    assert_eq!(table.remove(id1), Some("first"));
    assert_eq!(table.get(id1), None);

    let id2 = table.insert("second").expect("the table has room");
    assert_ne!(id1, id2);
    assert_eq!(id1 & u64::from(u32::MAX), id2 & u64::from(u32::MAX));
    assert_eq!(table.get(id1), None);
    assert_eq!(table.get(id2), Some("second"));
    assert_eq!(table.get(1), None);
}

#[test]
fn a_filter_can_have_900_conditions() {
    let (schema_ptr, ids) = build_full_schema();
    let (engine, _) = open_engine(
        ":memory:",
        FactsOpenMode::FactsOpenOrCreate,
        as_ref(schema_ptr),
    );
    let mut err = poisoned_uninit();
    assert_eq!(
        facts_migrate(engine, Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let folders = [empty_txt(), empty_txt()];
    let partition = open_partition(
        engine,
        "p1",
        &folders,
        FactsPartitionMode::FactsPartitionCreate,
    );
    for negates in [false, true] {
        query_with_900_conditions(engine, partition, &ids, negates);
    }
    assert_eq!(facts_close(engine, Some(&mut err)), FactsErrorCode::FactsOk);
    free_schema(schema_ptr);
}

/// Runs a filter that is as deep as it can be. If it `negates`, half of its conditions are negations.
fn query_with_900_conditions(
    engine: FactsEngine,
    partition: FactsPartition,
    ids: &FullSchemaIds,
    negates: bool,
) {
    let mut err = poisoned_uninit();
    let mut filter_out = poisoned_uninit();
    assert_eq!(
        facts_filter_create(engine, ids.kind, Some(&mut filter_out), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    let filter = assume_init(filter_out);
    for value in 0..(if negates { 450 } else { 900 }) {
        assert_eq!(
            facts_filter_integer(Some(as_mut(filter)), ids.p_int, value, Some(&mut err)),
            FactsErrorCode::FactsOk
        );
        if value > 0 {
            assert_eq!(
                facts_filter_or(Some(as_mut(filter)), Some(&mut err)),
                FactsErrorCode::FactsOk
            );
        }
        if negates {
            assert_eq!(
                facts_filter_not(Some(as_mut(filter)), Some(&mut err)),
                FactsErrorCode::FactsOk
            );
        }
    }
    assert_eq!(
        facts_filter_integer(Some(as_mut(filter)), ids.p_int, 900, Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    assert_eq!(
        facts_filter_not(Some(as_mut(filter)), Some(&mut err)),
        FactsErrorCode::FactsErrorInvalidArgument
    );
    let mut query = poisoned_uninit();
    assert_eq!(
        facts_query_current(
            partition,
            ids.kind,
            Some(as_ref(filter)),
            Some(&mut query),
            Some(&mut err),
        ),
        FactsErrorCode::FactsOk
    );
    let query = assume_init(query);
    let mut data = poisoned_uninit();
    assert_eq!(
        facts_query_next(query, 10, NO_CANCEL, Some(&mut data), Some(&mut err)),
        FactsErrorCode::FactsOk
    );
    free_data(assume_init(data));
    free_filter(filter);
}

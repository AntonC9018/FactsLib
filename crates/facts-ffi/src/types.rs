//! Shared C ABI constants, value types, enums, and text helpers.

use std::mem::MaybeUninit;
use std::time::{SystemTime, UNIX_EPOCH};

use facts_core::{
    AttemptId, FileMeta, Fingerprint, Hash, Keep, KindId, PropertyId, PropertyType, RuleId, RunId,
    Timestamp, Value,
};

use crate::error::{FactsText, Failure};

/// The number of `FACTS_PARTITION_KEY`.
pub const FACTS_PARTITION_KEY_NUMBER: u32 = u32::MAX - 1;

/// Used as the kind of a partition key in schema declarations and batches. `cbindgen.toml` defines it
/// for C, since cbindgen would write a struct in a way that not every C++ compiler accepts.
///
/// cbindgen:ignore
pub const FACTS_PARTITION_KEY: FactsKindId = FactsKindId {
    number: FACTS_PARTITION_KEY_NUMBER,
};

/// Names a fact kind of a schema. Kinds are numbered from 0 in the order they were added.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsKindId {
    pub number: u32,
}

impl From<KindId> for FactsKindId {
    fn from(kind: KindId) -> Self {
        Self { number: kind.0 }
    }
}

impl From<FactsKindId> for KindId {
    fn from(kind: FactsKindId) -> Self {
        Self(kind.number)
    }
}

/// Names a property of a kind or of the partition key. The properties of each are numbered from 0 in
/// the order they were added.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsPropertyId {
    pub number: u32,
}

impl From<PropertyId> for FactsPropertyId {
    fn from(property: PropertyId) -> Self {
        Self { number: property.0 }
    }
}

impl From<FactsPropertyId> for PropertyId {
    fn from(property: FactsPropertyId) -> Self {
        Self(property.number)
    }
}

/// A list of properties of one kind.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsPropertyIds {
    /// The first of `count` ids. May be NULL if there are none.
    pub items: *const FactsPropertyId,
    pub count: u32,
}

/// Names a rule of a schema. Rules are numbered from 0 in the order they were added.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsRuleId {
    pub number: u32,
}

impl From<RuleId> for FactsRuleId {
    fn from(rule: RuleId) -> Self {
        Self { number: rule.0 }
    }
}

impl From<FactsRuleId> for RuleId {
    fn from(rule: FactsRuleId) -> Self {
        Self(rule.number)
    }
}

/// Names an input of a rule. The inputs of each rule are numbered from 0 in the order they were
/// added.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsInputId {
    pub rule: FactsRuleId,
    pub number: u32,
}

/// A BLAKE3-256 hash.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsHash {
    pub bytes: [u8; 32],
}

impl From<Hash> for FactsHash {
    fn from(hash: Hash) -> Self {
        Self { bytes: hash.0 }
    }
}

impl From<FactsHash> for Hash {
    fn from(hash: FactsHash) -> Self {
        Self(hash.bytes)
    }
}

/// A point in time: 100 ns ticks since 1970 UTC.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsTimestamp {
    pub ticks: i64,
}

impl From<Timestamp> for FactsTimestamp {
    fn from(timestamp: Timestamp) -> Self {
        Self { ticks: timestamp.0 }
    }
}

impl From<FactsTimestamp> for Timestamp {
    fn from(timestamp: FactsTimestamp) -> Self {
        Self(timestamp.ticks)
    }
}

/// Names a run in its database.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsRunId {
    pub id: u64,
}

impl From<RunId> for FactsRunId {
    fn from(run: RunId) -> Self {
        Self {
            id: run.0.cast_unsigned(),
        }
    }
}

/// Names an attempt in its database.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsAttemptId {
    pub id: u64,
}

impl From<AttemptId> for FactsAttemptId {
    fn from(attempt: AttemptId) -> Self {
        Self {
            id: attempt.0.cast_unsigned(),
        }
    }
}

impl From<FactsAttemptId> for AttemptId {
    fn from(attempt: FactsAttemptId) -> Self {
        Self(attempt.id.cast_signed())
    }
}

/// Size, modification timestamp, and content hash of a file.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsFile {
    pub size: i64,
    pub modified_at: FactsTimestamp,
    pub hash: FactsHash,
}

impl From<FileMeta> for FactsFile {
    fn from(meta: FileMeta) -> Self {
        Self {
            size: meta.size,
            modified_at: meta.modified_at.into(),
            hash: meta.hash.into(),
        }
    }
}

impl From<FactsFile> for FileMeta {
    fn from(file: FactsFile) -> Self {
        Self {
            size: file.size,
            modified_at: file.modified_at.into(),
            hash: file.hash.into(),
        }
    }
}

/// The value of a file property.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsFileValue {
    /// Name of the input folder, or empty for a file that a job wrote.
    pub folder: FactsText,
    /// Path within the folder.
    pub path: FactsText,
    /// Path on disk, or empty if the folder is not configured.
    pub full_path: FactsText,
    pub file: FactsFile,
}

/// Counts of changes saved by a change set.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsChanges {
    pub added: u32,
    pub changed: u32,
    pub retracted: u32,
    /// Changes that did nothing, such as withdrawing a manual entry that does not exist.
    pub unchanged: u32,
    /// Manual entries that were added or replaced.
    pub manual_entries: u32,
    pub withdrawn_entries: u32,
    pub rerun_requests: u32,
}

/// The logical type of a property.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsType {
    FactsInteger = 1,
    FactsTimestamp = 2,
    FactsBoolean = 3,
    FactsText = 4,
    FactsBytes = 5,
    FactsFile = 6,
}

impl TryFrom<u32> for FactsType {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::FactsInteger),
            2 => Ok(Self::FactsTimestamp),
            3 => Ok(Self::FactsBoolean),
            4 => Ok(Self::FactsText),
            5 => Ok(Self::FactsBytes),
            6 => Ok(Self::FactsFile),
            _ => Err("Unknown `type` value"),
        }
    }
}

impl From<FactsType> for PropertyType {
    fn from(value: FactsType) -> Self {
        match value {
            FactsType::FactsInteger => Self::Integer,
            FactsType::FactsTimestamp => Self::Timestamp,
            FactsType::FactsBoolean => Self::Boolean,
            FactsType::FactsText => Self::Text,
            FactsType::FactsBytes => Self::Bytes,
            FactsType::FactsFile => Self::File,
        }
    }
}

/// What the engine stores for a property value.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsKeep {
    FactsKeepValue = 0,
    FactsKeepFingerprint = 1,
    FactsKeepHash = 2,
}

impl TryFrom<u32> for FactsKeep {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::FactsKeepValue),
            1 => Ok(Self::FactsKeepFingerprint),
            2 => Ok(Self::FactsKeepHash),
            _ => Err("Unknown `keep` value"),
        }
    }
}

impl From<FactsKeep> for Keep {
    fn from(value: FactsKeep) -> Self {
        match value {
            FactsKeep::FactsKeepValue => Self::Value,
            FactsKeep::FactsKeepFingerprint => Self::Fingerprint,
            FactsKeep::FactsKeepHash => Self::Hash,
        }
    }
}

/// Flags describing a declared property.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsPropertyFlags {
    FactsPropertyKey = 1,
    FactsPropertyOptional = 2,
}

impl FactsPropertyFlags {
    pub(crate) const fn bits(self) -> u32 {
        match self {
            Self::FactsPropertyKey => 1,
            Self::FactsPropertyOptional => 2,
        }
    }
}

/// Controls whether opening a database creates a missing file.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsOpenMode {
    FactsOpenOrCreate = 0,
    FactsOpenExisting = 1,
}

impl TryFrom<u32> for FactsOpenMode {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::FactsOpenOrCreate),
            1 => Ok(Self::FactsOpenExisting),
            _ => Err("Unknown `mode` value"),
        }
    }
}

/// Controls whether opening a partition requires it to exist, be new, or either.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsPartitionMode {
    FactsPartitionOpen = 0,
    FactsPartitionCreate = 1,
    FactsPartitionOpenOrCreate = 2,
}

impl TryFrom<u32> for FactsPartitionMode {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::FactsPartitionOpen),
            1 => Ok(Self::FactsPartitionCreate),
            2 => Ok(Self::FactsPartitionOpenOrCreate),
            _ => Err("Unknown `mode` value"),
        }
    }
}

/// Reads an enum that C passed, or fails if it has no such value.
///
/// A Rust enum with an unknown number is undefined behaviour, so functions and structs of the C
/// interface take a `MaybeUninit` of it. `facts.h` shows that as the enum itself.
///
/// # Safety
/// `value` must be initialized, but with any number.
pub(crate) unsafe fn read_enum<T>(value: &MaybeUninit<T>) -> Result<T, Failure>
where
    T: TryFrom<u32, Error = &'static str>,
{
    const { assert!(size_of::<T>() == size_of::<u32>()) };
    // SAFETY: both have the same size, and the caller guarantees that `value` is initialized.
    let number: u32 = unsafe { std::mem::transmute_copy(value) };
    T::try_from(number).map_err(Failure::invalid_argument)
}

/// Converts a borrowed `FactsText` to a byte slice.
///
/// # Safety
/// If `text.length > 0`, `text.data` must be valid for reading `text.length` bytes for `'a`.
pub(crate) unsafe fn text_as_bytes<'a>(
    text: FactsText,
    name: &'static str,
) -> Result<&'a [u8], Failure> {
    if text.length == 0 {
        return Ok(&[]);
    }
    if text.data.is_null() {
        return Err(Failure::invalid_argument(name));
    }
    if isize::try_from(text.length).is_err() {
        return Err(Failure::invalid_argument("`length` is out of range"));
    }
    // SAFETY: `text.data` is non-null, `text.length <= isize::MAX`, and the caller guarantees
    // `text.data` is valid for `text.length` bytes.
    Ok(unsafe { std::slice::from_raw_parts(text.data, text.length) })
}

/// Converts a borrowed `FactsText` to a validated UTF-8 string slice.
///
/// # Safety
/// If `text.length > 0`, `text.data` must be valid for reading `text.length` bytes for `'a`.
pub(crate) unsafe fn text_as_str<'a>(
    text: FactsText,
    null_message: &'static str,
    utf8_message: &'static str,
) -> Result<&'a str, Failure> {
    // SAFETY: forwarded from caller.
    let bytes = unsafe { text_as_bytes(text, null_message) }?;
    std::str::from_utf8(bytes)
        .ok()
        .ok_or_else(|| Failure::invalid_argument(utf8_message))
}

/// Reads the member `name` of the parameter `declaration`.
///
/// # Safety
/// `name` must be readable for `'a`.
pub(crate) unsafe fn read_declared_name<'a>(name: FactsText) -> Result<&'a str, Failure> {
    // SAFETY: forwarded from caller.
    unsafe {
        text_as_str(
            name,
            "`declaration.name.data` is NULL",
            "`declaration.name` is not valid UTF-8",
        )
    }
}

/// Borrows a Rust byte slice as a `FactsText`.
pub(crate) fn bytes_to_facts_text(bytes: &[u8]) -> FactsText {
    if bytes.is_empty() {
        FactsText {
            data: std::ptr::null(),
            length: 0,
        }
    } else {
        FactsText {
            data: bytes.as_ptr(),
            length: bytes.len(),
        }
    }
}

/// Reads the number that the host passes for an integer or boolean property.
pub(crate) fn integer_value<'a>(
    property: FactsPropertyId,
    property_type: PropertyType,
    number: i64,
) -> Result<Value<'a>, Failure> {
    match (property_type, number) {
        (PropertyType::Integer, _) => Ok(Value::Integer(number)),
        (PropertyType::Boolean, 0) => Ok(Value::Boolean(false)),
        (PropertyType::Boolean, 1) => Ok(Value::Boolean(true)),
        (PropertyType::Boolean, _) => Err(Failure::invalid_property(
            "The value of a boolean property must be 0 or 1",
            property,
        )),
        _ => Err(Failure::invalid_property(
            "Property is not an integer or boolean",
            property,
        )),
    }
}

/// Reads the text that the host passes for a text or bytes property.
///
/// # Safety
/// If `value.length > 0`, `value.data` must be valid for reading `value.length` bytes for `'a`.
pub(crate) unsafe fn text_value<'a>(
    property: FactsPropertyId,
    property_type: PropertyType,
    value: FactsText,
) -> Result<Value<'a>, Failure> {
    const NULL: &str = "`value.data` is NULL";
    match property_type {
        PropertyType::Text => {
            // SAFETY: forwarded from caller.
            unsafe { text_as_str(value, NULL, "`value` is not valid UTF-8") }.map(Value::Text)
        }
        PropertyType::Bytes => {
            // SAFETY: forwarded from caller.
            unsafe { text_as_bytes(value, NULL) }.map(Value::Bytes)
        }
        PropertyType::Integer
        | PropertyType::Timestamp
        | PropertyType::Boolean
        | PropertyType::File => Err(Failure::invalid_property(
            "Property is not text or bytes",
            property,
        )),
    }
}

/// Reads the bytes that the host passes as a fingerprint.
///
/// # Safety
/// If `value.length > 0`, `value.data` must be valid for reading `value.length` bytes.
pub(crate) unsafe fn text_as_fingerprint(value: FactsText) -> Result<Fingerprint, Failure> {
    // SAFETY: forwarded from caller.
    let bytes = unsafe { text_as_bytes(value, "`value.data` is NULL") }?;
    Fingerprint::from_bytes(bytes)
        .ok_or_else(|| Failure::invalid_argument("Fingerprint length must be at most 32 bytes"))
}

/// Returns the current time.
pub(crate) fn now() -> Result<Timestamp, Failure> {
    system_time_to_ticks(SystemTime::now())
}

/// Converts a `SystemTime` to 100 ns ticks since 1970-01-01T00:00:00Z.
pub(crate) fn system_time_to_ticks(time: SystemTime) -> Result<Timestamp, Failure> {
    let (distance, is_before) = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => (after, false),
        Err(err) => (err.duration(), true),
    };
    let distance = i64::try_from(distance.as_nanos() / 100)
        .map_err(|err| Failure::internal(format!("timestamp ticks overflow: {err}")))?;
    let ticks = if is_before {
        distance.saturating_neg()
    } else {
        distance
    };
    Ok(Timestamp(ticks))
}

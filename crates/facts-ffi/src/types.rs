//! Shared C ABI constants, value types, enums, and text helpers.

use std::time::{SystemTime, UNIX_EPOCH};

use facts_core::{FileMeta, Hash, Keep, PropertyType, Timestamp};

use crate::error::{FactsText, Failure};

/// Used as the kind of a partition key in schema declarations and batches.
pub const FACTS_PARTITION_KEY: u32 = u32::MAX - 1;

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

/// Counts of changes saved by a change set.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsChanges {
    pub added: u32,
    pub changed: u32,
    pub retracted: u32,
    pub unchanged: u32,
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
    FactsPropertyIndexed = 4,
}

impl FactsPropertyFlags {
    pub(crate) const fn bits(self) -> u32 {
        match self {
            Self::FactsPropertyKey => 1,
            Self::FactsPropertyOptional => 2,
            Self::FactsPropertyIndexed => 4,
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
    // SAFETY: the caller guarantees `text.data` is valid for `text.length` bytes.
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

/// Converts a `SystemTime` to 100 ns ticks since 1970-01-01T00:00:00Z.
pub(crate) fn system_time_to_ticks(time: SystemTime) -> Result<Timestamp, Failure> {
    let ticks = match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => {
            let secs = i64::try_from(duration.as_secs())
                .map_err(|err| Failure::internal(format!("timestamp seconds overflow: {err}")))?;
            let subsec_ticks = i64::from(duration.subsec_nanos() / 100);
            secs.checked_mul(10_000_000)
                .and_then(|s| s.checked_add(subsec_ticks))
                .ok_or_else(|| Failure::internal("timestamp ticks overflow".to_owned()))?
        }
        Err(err) => {
            let duration = err.duration();
            let secs = i64::try_from(duration.as_secs())
                .map_err(|err| Failure::internal(format!("timestamp seconds overflow: {err}")))?;
            let subsec_ticks = i64::from(duration.subsec_nanos() / 100);
            let total = secs
                .checked_mul(10_000_000)
                .and_then(|s| s.checked_add(subsec_ticks))
                .ok_or_else(|| Failure::internal("timestamp ticks overflow".to_owned()))?;
            total
                .checked_neg()
                .ok_or_else(|| Failure::internal("timestamp ticks underflow".to_owned()))?
        }
    };
    Ok(Timestamp(ticks))
}

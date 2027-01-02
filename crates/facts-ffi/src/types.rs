//! Shared C ABI constants, value types, enums, and text helpers.

use std::mem::MaybeUninit;
use std::time::SystemTime;

use facts_core::OutputFolderId;
use facts_core::{
    AttemptId, ChangeSetId, FileHashing, FileMeta, FileOrigin, FileWriterId, Fingerprint, Hash,
    ImplementationVersion, Keep, KindId, PropertyId, PropertyType, RelativePath, RuleId, RunId,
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

/// The number of `FACTS_ALL_RULES`.
pub const FACTS_ALL_RULES_NUMBER: u32 = u32::MAX;

/// Used as the rule of `facts_query_jobs` and `facts_query_job_details`. `cbindgen.toml` defines it for C.
///
/// cbindgen:ignore
pub const FACTS_ALL_RULES: FactsRuleId = FactsRuleId {
    number: FACTS_ALL_RULES_NUMBER,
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

/// Names an output folder of a schema. They are numbered from 0 in the order they were added.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsOutputFolderId {
    pub number: u32,
}

impl From<OutputFolderId> for FactsOutputFolderId {
    fn from(folder: OutputFolderId) -> Self {
        Self { number: folder.0 }
    }
}

impl From<FactsOutputFolderId> for OutputFolderId {
    fn from(folder: FactsOutputFolderId) -> Self {
        Self(folder.number)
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

/// The version of the host's code for the jobs of a rule, at least 1.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsImplementationVersion {
    pub number: u32,
}

impl From<FactsImplementationVersion> for ImplementationVersion {
    fn from(version: FactsImplementationVersion) -> Self {
        Self(version.number)
    }
}

impl From<ImplementationVersion> for FactsImplementationVersion {
    fn from(version: ImplementationVersion) -> Self {
        Self { number: version.0 }
    }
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

impl From<FactsRunId> for RunId {
    fn from(run: FactsRunId) -> Self {
        Self(run.id.cast_signed())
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

/// Where a file came from.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsFileSource {
    /// It is in an input folder.
    FactsFileInput = 0,
    /// A job wrote it.
    FactsFileJob = 1,
    /// A change set wrote it.
    FactsFileChangeSet = 2,
}

impl TryFrom<u32> for FactsFileSource {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::FactsFileInput),
            1 => Ok(Self::FactsFileJob),
            2 => Ok(Self::FactsFileChangeSet),
            _ => Err("Unknown `source` value"),
        }
    }
}

/// When to hash a file that was recorded before.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsFileHashing {
    /// Only if its size or time is another. So an edit that kept both is not noticed.
    FactsHashIfSizeOrTimeChanged = 0,
    FactsHashAlways = 1,
}

impl TryFrom<u32> for FactsFileHashing {
    type Error = &'static str;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::FactsHashIfSizeOrTimeChanged),
            1 => Ok(Self::FactsHashAlways),
            _ => Err("Unknown `hashing` value"),
        }
    }
}

impl From<FactsFileHashing> for FileHashing {
    fn from(hashing: FactsFileHashing) -> Self {
        match hashing {
            FactsFileHashing::FactsHashIfSizeOrTimeChanged => Self::IfSizeOrTimeChanged,
            FactsFileHashing::FactsHashAlways => Self::Always,
        }
    }
}

/// Flags of a file.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsFileFlags {
    /// The file changed so shortly before it was hashed that another change could have the same time. So
    /// its hash is not reused.
    FactsFileHashAgain = 1,
}

impl FactsFileFlags {
    pub(crate) const fn bits(self) -> u32 {
        match self {
            Self::FactsFileHashAgain => 1,
        }
    }
}

/// What the engine knows about a file. Hosts only copy it between the functions that return and take it.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsFile {
    pub size: i64,
    pub modified_at: FactsTimestamp,
    pub hash: FactsHash,
    pub source: MaybeUninit<FactsFileSource>,
    /// Number of the attempt or change set that wrote it. 0 for a file of an input folder.
    pub written_by: i64,
    /// Which of the files of `written_by` it is, from 0.
    pub index: u32,
    /// Any combination of them.
    pub flags: MaybeUninit<FactsFileFlags>,
}

impl FactsFile {
    pub(crate) fn new(origin: FileOrigin<'_>, meta: FileMeta) -> Self {
        let (source, written_by, index) = match origin {
            FileOrigin::InputFolder(_) => (FactsFileSource::FactsFileInput, 0, 0),
            FileOrigin::Written {
                by: FileWriterId::Attempt(attempt),
                index,
            } => (FactsFileSource::FactsFileJob, attempt.0, index),
            FileOrigin::Written {
                by: FileWriterId::ChangeSet(change_set),
                index,
            } => (FactsFileSource::FactsFileChangeSet, change_set.0, index),
        };
        Self {
            size: meta.size,
            modified_at: meta.modified_at.into(),
            hash: meta.hash.into(),
            source: MaybeUninit::new(source),
            written_by,
            index,
            flags: combine_flags(if meta.hash_again {
                FactsFileFlags::FactsFileHashAgain.bits()
            } else {
                0
            }),
        }
    }

    /// # Safety
    /// `flags` must be initialized, but with any number.
    pub(crate) unsafe fn meta(&self) -> Result<FileMeta, Failure> {
        let hash_again = FactsFileFlags::FactsFileHashAgain.bits();
        // SAFETY: forwarded from caller.
        let flags = unsafe { read_flags(&self.flags) };
        if flags & !hash_again != 0 {
            return Err(Failure::invalid_argument("Unknown bits in `flags`"));
        }
        Ok(FileMeta {
            size: self.size,
            modified_at: self.modified_at.into(),
            hash: self.hash.into(),
            hash_again: flags & hash_again != 0,
        })
    }

    /// Returns where the file is, with the name of its input `folder`, which is empty if it was written.
    ///
    /// # Safety
    /// `source` must be initialized.
    pub(crate) unsafe fn origin<'a>(&self, folder: &'a str) -> Result<FileOrigin<'a>, Failure> {
        // SAFETY: forwarded from caller.
        let source = unsafe { read_enum(&self.source) }?;
        let by = match source {
            FactsFileSource::FactsFileInput => {
                if folder.is_empty() {
                    return Err(Failure::invalid_argument(
                        "`folder` is empty, but the file is from an input folder",
                    ));
                }
                return Ok(FileOrigin::InputFolder(folder));
            }
            FactsFileSource::FactsFileJob => FileWriterId::Attempt(AttemptId(self.written_by)),
            FactsFileSource::FactsFileChangeSet => {
                FileWriterId::ChangeSet(ChangeSetId(self.written_by))
            }
        };
        if !folder.is_empty() {
            return Err(Failure::invalid_argument(
                "`folder` is not empty, but the file is not from an input folder",
            ));
        }
        Ok(FileOrigin::Written {
            by,
            index: self.index,
        })
    }
}

/// The value of a file property.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FactsFileValue {
    /// Name of the input folder, or empty for a file that a job or change set wrote.
    pub folder: FactsText,
    /// Path within the input folder, or the name that the file was created with.
    pub path: FactsText,
    /// Path on disk, or empty if the input folder is not configured.
    pub full_path: FactsText,
    pub file: FactsFile,
}

impl FactsFileValue {
    /// The texts are valid as long as those that are given.
    pub(crate) fn new(
        (origin, path, meta): (FileOrigin<'_>, RelativePath<'_>, FileMeta),
        full_path: &str,
    ) -> Self {
        let folder = match origin {
            FileOrigin::InputFolder(name) => name,
            FileOrigin::Written { .. } => "",
        };
        Self {
            folder: bytes_to_facts_text(folder.as_bytes()),
            path: bytes_to_facts_text(path.as_str().as_bytes()),
            full_path: bytes_to_facts_text(full_path.as_bytes()),
            file: FactsFile::new(origin, meta),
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

/// Joins flags for C. A Rust enum can only be one of its own values, so the C interface has a
/// `MaybeUninit` of it, which `facts.h` shows as the enum itself.
pub(crate) const fn combine_flags<T>(bits: u32) -> MaybeUninit<T> {
    const { assert!(size_of::<T>() == size_of::<u32>()) };
    // SAFETY: both have the same size, and a `MaybeUninit` can hold anything.
    unsafe { std::mem::transmute_copy(&bits) }
}

/// Like [`combine_flags`], for those of `flags` whose condition is true.
pub(crate) fn flags_if<T, const N: usize>(flags: [(bool, u32); N]) -> MaybeUninit<T> {
    let set = flags.iter().filter(|(is_set, _)| *is_set);
    combine_flags(set.fold(0, |bits, (_, flag)| bits | flag))
}

/// Reads flags that C passed, which can have unknown bits.
///
/// # Safety
/// `flags` must be initialized, but with any number.
pub(crate) const unsafe fn read_flags<T>(flags: &MaybeUninit<T>) -> u32 {
    const { assert!(size_of::<T>() == size_of::<u32>()) };
    // SAFETY: both have the same size, and the caller guarantees that `flags` is initialized.
    unsafe { std::mem::transmute_copy(flags) }
}

/// Returns what a combination of flags means in the core, or `None` if it has unknown ones. `known` has all
/// flags.
pub(crate) fn parse_flags<T>(flags: u32, known: impl IntoIterator<Item = (u32, T)>) -> Option<T>
where
    T: Default + std::ops::BitOr<Output = T>,
{
    let mut unknown = flags;
    let mut all = T::default();
    for (flag, meaning) in known {
        if flags & flag != 0 {
            unknown &= !flag;
            all = all | meaning;
        }
    }
    (unknown == 0).then_some(all)
}

/// Reads an enum of options, which has its default if there are no options.
///
/// # Safety
/// `value` must be initialized, but with any number.
pub(crate) unsafe fn read_option<T, R>(value: Option<&MaybeUninit<T>>) -> Result<R, Failure>
where
    T: TryFrom<u32, Error = &'static str> + Into<R>,
    R: Default,
{
    match value {
        // SAFETY: forwarded from caller.
        Some(value) => Ok(unsafe { read_enum(value) }?.into()),
        None => Ok(R::default()),
    }
}

/// Reads a flag of a C caller, which can have any number that is not 0 for true.
///
/// # Safety
/// `value` must be initialized, but with any number.
pub(crate) unsafe fn read_flag(value: MaybeUninit<bool>) -> bool {
    // SAFETY: a `bool` is one byte, and any byte is a valid number.
    let number: u8 = unsafe { std::mem::transmute::<MaybeUninit<bool>, u8>(value) };
    number != 0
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
    Timestamp::of(SystemTime::now())
        .ok_or_else(|| Failure::internal("the current time is out of range".to_owned()))
}

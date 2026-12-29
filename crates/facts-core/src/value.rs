//! Hashes, fingerprints, timestamps, file metadata, and borrowed values.

use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::relative_path::RelativePath;
use crate::runs::AttemptId;
use crate::schema::{Keep, PropertyType};

const FINGERPRINT_MAX_LEN: usize = 32;
const FINGERPRINT_MAX_LEN_U8: u8 = 32;

/// A BLAKE3-256 hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hash(pub [u8; 32]);

impl fmt::Display for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

impl Hash {
    /// Computes the BLAKE3-256 hash of `bytes`.
    #[must_use]
    pub fn of_bytes(bytes: &[u8]) -> Self {
        Self(*blake3::hash(bytes).as_bytes())
    }
}

/// Hashes large content in parts.
#[derive(Debug, Default)]
pub struct Hasher {
    inner: blake3::Hasher,
}

impl Hasher {
    /// Creates a new streaming BLAKE3-256 hasher.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds more bytes into the hasher.
    pub fn update(&mut self, bytes: &[u8]) {
        self.inner.update(bytes);
    }

    /// Finalizes the hasher and returns the resulting hash.
    #[must_use]
    pub fn finish(self) -> Hash {
        Hash(*self.inner.finalize().as_bytes())
    }
}

/// The value itself if `len` is under 32, otherwise its hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fingerprint {
    bytes: [u8; 32],
    len: u8,
}

impl Fingerprint {
    /// The fingerprint of an empty text.
    pub(crate) const EMPTY: Self = Self {
        bytes: [0; 32],
        len: 0,
    };

    /// Computes the fingerprint of `value`, returning `None` for [`Value::Missing`].
    #[must_use]
    pub fn of(value: Value<'_>) -> Option<Self> {
        match value {
            Value::Missing => None,
            Value::Integer(n) => Self::from_bytes(&n.to_le_bytes()),
            Value::Timestamp(Timestamp(t)) => Self::from_bytes(&t.to_le_bytes()),
            Value::Boolean(b) => Self::from_bytes(&[u8::from(b)]),
            Value::Text(s) => Some(raw_or_hash(s.as_bytes())),
            Value::Bytes(b) => Some(raw_or_hash(b)),
            Value::Hash(Hash(h)) => Self::from_bytes(&h),
            Value::Fingerprint(fp) => Some(fp),
            Value::File { meta, .. } => Self::from_bytes(&meta.hash.0),
        }
    }

    /// Wraps already-computed fingerprint bytes of length at most 32.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > FINGERPRINT_MAX_LEN {
            return None;
        }
        let len = u8::try_from(bytes.len()).ok()?;
        let mut buf = [0u8; FINGERPRINT_MAX_LEN];
        if let Some(target) = buf.get_mut(..bytes.len()) {
            target.copy_from_slice(bytes);
        }
        Some(Self { bytes: buf, len })
    }

    /// Returns the active fingerprint bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        self.bytes.get(..usize::from(self.len)).unwrap_or(&[])
    }
}

fn raw_or_hash(bytes: &[u8]) -> Fingerprint {
    if bytes.len() < FINGERPRINT_MAX_LEN
        && let Some(fp) = Fingerprint::from_bytes(bytes)
    {
        return fp;
    }
    Fingerprint {
        bytes: Hash::of_bytes(bytes).0,
        len: FINGERPRINT_MAX_LEN_U8,
    }
}

/// A point in time: 100 ns ticks since 1970 UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(pub i64);

impl Timestamp {
    /// Returns `None` if `time` is too far from 1970, about 29,000 years.
    #[must_use]
    pub fn of(time: SystemTime) -> Option<Self> {
        let (distance, is_before) = match time.duration_since(UNIX_EPOCH) {
            Ok(after) => (after, false),
            Err(error) => (error.duration(), true),
        };
        let distance = i64::try_from(distance.as_nanos() / 100).ok()?;
        Some(Self(if is_before {
            distance.saturating_neg()
        } else {
            distance
        }))
    }

    /// Returns `None` if the system cannot represent the time.
    pub(crate) fn to_system_time(self) -> Option<SystemTime> {
        const PER_SECOND: u64 = 10_000_000;
        let distance = self.0.unsigned_abs();
        let rest = Duration::from_nanos((distance % PER_SECOND).saturating_mul(100));
        let distance = Duration::from_secs(distance / PER_SECOND).saturating_add(rest);
        if self.0 < 0 {
            UNIX_EPOCH.checked_sub(distance)
        } else {
            UNIX_EPOCH.checked_add(distance)
        }
    }
}

/// Size, modification timestamp, and content hash for a file value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileMeta {
    pub size: i64,
    pub modified_at: Timestamp,
    pub hash: Hash,
    /// Whether the file changed so shortly before it was hashed that another change could have the same
    /// time. Its hash cannot be reused then. Only files of input folders can have it.
    pub hash_again: bool,
}

/// A change set that wrote files. Its number is from the same counter as those of attempts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChangeSetId(pub i64);

/// What wrote files into a folder of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileWriterId {
    Attempt(AttemptId),
    ChangeSet(ChangeSetId),
}

/// Where a file is. Its path is relative to this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOrigin<'a> {
    /// A declared input folder, by its name.
    InputFolder(&'a str),
    /// The folder of an attempt or a change set. Its file with this `index` has the index in its name on
    /// disk, but not in its path.
    Written { by: FileWriterId, index: u32 },
}

/// A borrowed property value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value<'a> {
    Missing,
    Integer(i64),
    Timestamp(Timestamp),
    Boolean(bool),
    Text(&'a str),
    Bytes(&'a [u8]),
    Hash(Hash),
    Fingerprint(Fingerprint),
    File {
        origin: FileOrigin<'a>,
        path: RelativePath<'a>,
        meta: FileMeta,
    },
}

pub(crate) fn value_matches(property_type: PropertyType, keep: Keep, value: Value<'_>) -> bool {
    match value {
        Value::Missing => true,
        Value::Integer(_) => (property_type, keep) == (PropertyType::Integer, Keep::Value),
        Value::Timestamp(_) => (property_type, keep) == (PropertyType::Timestamp, Keep::Value),
        Value::Boolean(_) => (property_type, keep) == (PropertyType::Boolean, Keep::Value),
        Value::Text(_) => (property_type, keep) == (PropertyType::Text, Keep::Value),
        Value::Bytes(_) => (property_type, keep) == (PropertyType::Bytes, Keep::Value),
        Value::Hash(_) => {
            matches!(property_type, PropertyType::Text | PropertyType::Bytes) && keep == Keep::Hash
        }
        Value::Fingerprint(_) => {
            matches!(property_type, PropertyType::Text | PropertyType::Bytes)
                && keep == Keep::Fingerprint
        }
        Value::File { .. } => (property_type, keep) == (PropertyType::File, Keep::Value),
    }
}

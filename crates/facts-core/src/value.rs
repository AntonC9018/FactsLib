//! Hashes, fingerprints, timestamps, file metadata, and borrowed values.

use crate::schema::{Keep, PropertyType};

const FINGERPRINT_MAX_LEN: usize = 32;
const FINGERPRINT_MAX_LEN_U8: u8 = 32;

/// A BLAKE3-256 hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hash(pub [u8; 32]);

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

/// Size, modification timestamp, and content hash for a file value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileMeta {
    pub size: i64,
    pub modified_at: Timestamp,
    pub hash: Hash,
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
    /// `folder` is `None` for a file a job wrote.
    File {
        folder: Option<&'a str>,
        path: &'a str,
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

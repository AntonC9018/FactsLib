//! What the tests of several crates share. Nothing that ships depends on it.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use facts_core::{
    FileMeta, Fingerprint, Hash, Keep, Property, PropertyRole, PropertyType, Timestamp, Value,
};

static INIT_SQLITE: OnceLock<Result<(), String>> = OnceLock::new();
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

/// Makes the process use the bundled SQLite.
pub fn init_sqlite() -> Result<(), Box<dyn Error>> {
    INIT_SQLITE
        .get_or_init(|| facts_sqlite_init::use_bundled().map_err(|e| format!("{e:?}")))
        .clone()
        .map_err(Into::into)
}

/// Where tests put their files. On Linux this is in memory, so that they do not wait for the disk.
#[must_use]
pub fn temp_root() -> PathBuf {
    let in_memory = Path::new("/dev/shm");
    if in_memory.is_dir() {
        in_memory.to_owned()
    } else {
        std::env::temp_dir()
    }
}

/// The path of a new database, which is deleted at the end.
#[derive(Debug)]
pub struct TempDbFile {
    path: PathBuf,
}

impl TempDbFile {
    #[must_use]
    pub fn new(label: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let path = temp_root().join(format!("factslib_test_{label}_{pid}_{id}.db"));
        let file = Self { path };
        file.cleanup();
        file
    }

    pub fn path_str(&self) -> Result<&str, Box<dyn Error>> {
        self.path
            .to_str()
            .ok_or_else(|| "temp path is not valid UTF-8".into())
    }

    fn cleanup(&self) {
        let mut engine_folder = self.path.as_os_str().to_os_string();
        engine_folder.push(".facts");
        if std::fs::remove_dir_all(engine_folder).is_err() {
            // It exists only if the test started a run.
        }
        for suffix in ["", "-wal", "-shm"] {
            let mut full = self.path.as_os_str().to_os_string();
            full.push(suffix);
            if std::fs::remove_file(full).is_err() {
                // Best-effort cleanup for temp files that may not exist.
            }
        }
    }
}

impl Drop for TempDbFile {
    fn drop(&mut self) {
        self.cleanup();
    }
}

#[must_use]
pub fn prop(name: &str, property_type: PropertyType, keep: Keep, role: PropertyRole) -> Property {
    Property {
        name: name.to_owned(),
        property_type,
        keep,
        role,
    }
}

pub fn fp(value: Value<'_>) -> Result<Fingerprint, Box<dyn Error>> {
    Fingerprint::of(value).ok_or_else(|| "expected fingerprint".into())
}

#[must_use]
pub fn file_meta(size: i64, modified_at: i64, content: &[u8]) -> FileMeta {
    FileMeta {
        size,
        modified_at: Timestamp(modified_at),
        hash: Hash::of_bytes(content),
        hash_again: false,
    }
}

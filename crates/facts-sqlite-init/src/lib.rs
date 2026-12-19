//! Connects the bundled SQLite or the one of the host.
//!
//! Two copies of SQLite in one process can undo each other's file locks, so the first choice stays
//! for the rest of the process. All of rusqlite then calls the chosen copy.

mod version;

use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::ffi::{self, InitError};

pub use rusqlite::ffi::sqlite3_api_routines;
pub use version::SqliteVersion;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqliteSource {
    Bundled,
    Host,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SqliteInfo {
    pub source: SqliteSource,
    pub version: SqliteVersion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SqliteTooOld {
    pub found: SqliteVersion,
    pub required: SqliteVersion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UseBundledError {
    HostChosen,
    /// Using the bundled copy now would put two copies in the process.
    HostRefused(SqliteTooOld),
    /// A bug: the bundled copy does not fit rusqlite.
    Unusable(InitError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectHostError {
    InvalidTable,
    /// The bundled copy, or a different copy of the host.
    AnotherChosen,
    TooOld(SqliteTooOld),
    /// A bug: rusqlite refused the table for a reason that the engine does not know.
    Unusable(InitError),
}

enum Choice {
    None,
    Bundled,
    /// Each copy of SQLite has its own table, so the address of the table identifies the copy.
    Host {
        table: usize,
    },
    HostRefused(SqliteTooOld),
}

static CHOICE: Mutex<Choice> = Mutex::new(Choice::None);

unsafe extern "C" {
    safe fn facts_bundled_sqlite_api() -> *mut sqlite3_api_routines;
}

/// The chosen SQLite, or `None` if there is none yet.
pub fn info() -> Result<Option<SqliteInfo>, SqliteTooOld> {
    let source = match *lock_choice() {
        Choice::None => return Ok(None),
        Choice::Bundled => SqliteSource::Bundled,
        Choice::Host { .. } => SqliteSource::Host,
        Choice::HostRefused(too_old) => return Err(too_old),
    };
    Ok(Some(SqliteInfo {
        source,
        version: SqliteVersion::from_number(rusqlite::version_number()),
    }))
}

/// Chooses the bundled SQLite. Choosing it again does nothing.
pub fn use_bundled() -> Result<(), UseBundledError> {
    let mut choice = lock_choice();
    match *choice {
        Choice::None => {
            // SAFETY: the table is a constant of the SQLite compiled into this library.
            unsafe { ffi::rusqlite_extension_init2(facts_bundled_sqlite_api()) }
                .map_err(UseBundledError::Unusable)?;
            *choice = Choice::Bundled;
            Ok(())
        }
        Choice::Bundled => Ok(()),
        Choice::Host { .. } => Err(UseBundledError::HostChosen),
        Choice::HostRefused(too_old) => Err(UseBundledError::HostRefused(too_old)),
    }
}

/// Chooses the host's SQLite. Choosing the same copy again does nothing.
///
/// # Safety
/// `api` must be null or the table that SQLite passes to an extension. The host must not unload
/// that SQLite.
pub unsafe fn connect_host(api: *mut sqlite3_api_routines) -> Result<(), ConnectHostError> {
    if api.is_null() {
        return Err(ConnectHostError::InvalidTable);
    }
    let table = api.addr();
    let mut choice = lock_choice();
    match *choice {
        Choice::None => {}
        Choice::Host { table: chosen } if chosen == table => return Ok(()),
        Choice::Bundled | Choice::Host { .. } => return Err(ConnectHostError::AnotherChosen),
        Choice::HostRefused(too_old) => return Err(ConnectHostError::TooOld(too_old)),
    }
    // SAFETY: the pointer is not null, so the caller promises that it is SQLite's table.
    match unsafe { ffi::rusqlite_extension_init2(api) } {
        Ok(()) => {
            *choice = Choice::Host { table };
            Ok(())
        }
        Err(InitError::VersionMismatch {
            compile_time,
            runtime,
        }) => {
            let too_old = SqliteTooOld {
                found: SqliteVersion::from_number(runtime),
                required: SqliteVersion::from_number(compile_time),
            };
            *choice = Choice::HostRefused(too_old);
            Err(ConnectHostError::TooOld(too_old))
        }
        Err(InitError::NullFunctionPointer) => Err(ConnectHostError::InvalidTable),
        Err(error) => Err(ConnectHostError::Unusable(error)),
    }
}

/// A panic while the lock is held leaves the old choice in place, which is still correct.
fn lock_choice() -> MutexGuard<'static, Choice> {
    CHOICE.lock().unwrap_or_else(PoisonError::into_inner)
}

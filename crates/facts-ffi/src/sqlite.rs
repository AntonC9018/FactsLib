//! Choosing the SQLite that the engine uses.

use std::ffi::{c_char, c_int, c_void};
use std::mem::MaybeUninit;

use facts_sqlite_init::{
    ConnectHostError, SqliteSource, SqliteVersion, UseBundledError, sqlite3_api_routines,
};
use rusqlite::ffi::{SQLITE_ERROR, SQLITE_OK_LOAD_PERMANENTLY};

use crate::error::{FactsError, FactsErrorCode, Failure};
use crate::guard;

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactsSqliteSource {
    FactsSqliteNone = 0,
    FactsSqliteBundled = 1,
    FactsSqliteHost = 2,
}

/// How far `FactsSqliteVersion.packed` must be shifted right to get the major version.
pub const FACTS_SQLITE_VERSION_MAJOR_SHIFT: u32 = 20;
/// How far `FactsSqliteVersion.packed` must be shifted right to get the minor version, once masked
/// with `FACTS_SQLITE_VERSION_PART_MASK`.
pub const FACTS_SQLITE_VERSION_MINOR_SHIFT: u32 = 10;
/// Selects the minor version from the shifted `FactsSqliteVersion.packed`, or the patch from the
/// unshifted one.
pub const FACTS_SQLITE_VERSION_PART_MASK: u32 = 0x3FF;

/// A version of SQLite. Newer ones have a greater `packed`.
///
/// The major version is `packed >> FACTS_SQLITE_VERSION_MAJOR_SHIFT`. The minor one is
/// `packed >> FACTS_SQLITE_VERSION_MINOR_SHIFT & FACTS_SQLITE_VERSION_PART_MASK`, and the patch is
/// `packed & FACTS_SQLITE_VERSION_PART_MASK`. All are 0 if no SQLite is chosen yet.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactsSqliteVersion {
    pub packed: u32,
}

/// @brief Reports which SQLite the engine uses.
/// @param[out] source `FACTS_SQLITE_NONE` if none is chosen yet.
/// @param[out] version Its version.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT A pointer is NULL. If it is `error`, nothing is set.
/// @retval FACTS_ERROR_SQLITE_TOO_OLD The host's SQLite was refused, until the process ends.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_sqlite_info(
    source: Option<&mut MaybeUninit<FactsSqliteSource>>,
    version: Option<&mut MaybeUninit<FactsSqliteVersion>>,
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || {
        let source = source.ok_or_else(|| Failure::invalid_argument("`source` is NULL"))?;
        let version = version.ok_or_else(|| Failure::invalid_argument("`version` is NULL"))?;
        match facts_sqlite_init::info()? {
            None => {
                source.write(FactsSqliteSource::FactsSqliteNone);
                version.write(FactsSqliteVersion { packed: 0 });
            }
            Some(info) => {
                source.write(info.source.into());
                version.write(info.version.into());
            }
        }
        Ok(())
    })
}

/// @brief Chooses the bundled SQLite for the rest of the process. Choosing it again does nothing.
/// @param[out] error Set on failure. Must not be NULL.
/// @retval FACTS_OK Success.
/// @retval FACTS_ERROR_INVALID_ARGUMENT `error` is NULL.
/// @retval FACTS_ERROR_SQLITE_ALREADY_CHOSEN The engine uses the host's SQLite.
/// @retval FACTS_ERROR_SQLITE_TOO_OLD The host's SQLite was refused, until the process ends.
/// @retval FACTS_ERROR_INTERNAL A bug in the engine.
#[must_use]
#[unsafe(no_mangle)]
pub extern "C" fn facts_use_bundled_sqlite(
    error: Option<&mut MaybeUninit<FactsError>>,
) -> FactsErrorCode {
    guard::call(error, || Ok(facts_sqlite_init::use_bundled()?))
}

/// @brief Chooses the host's SQLite for the rest of the process.
///
/// This is the entry point of an SQLite extension: do not call it, but let SQLite load this library
/// as an extension. If that fails, `facts_sqlite_info` tells whether the SQLite is too old.
///
/// @param db Not used.
/// @param[out] error_message Set on failure. SQLite frees it.
/// @param api The functions of the host's SQLite, which must stay loaded.
/// @return A result code of SQLite.
///
/// # Safety
/// `api` must be null or the table that SQLite passes to an extension.
#[expect(unused_variables, reason = "SQLite decides the parameters")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sqlite3_facts_init(
    db: *mut c_void,
    error_message: Option<&mut MaybeUninit<*mut c_char>>,
    api: *const c_void,
) -> c_int {
    let api = api.cast_mut().cast::<sqlite3_api_routines>();
    let connected = guard::catch(|| {
        // SAFETY: the caller promises the same.
        unsafe { facts_sqlite_init::connect_host(api) }.map_err(Failure::from)
    });
    match connected {
        Ok(()) => SQLITE_OK_LOAD_PERMANENTLY,
        Err(failure) => {
            if let Some(error_message) = error_message {
                // SAFETY: the caller promises the same.
                error_message.write(unsafe { copy_for_host(api, &failure.to_string()) });
            }
            SQLITE_ERROR
        }
    }
}

/// Copies `text` into memory that the host's SQLite frees. The result is null if it has none.
///
/// # Safety
/// `api` must be null or the table that SQLite passes to an extension.
unsafe fn copy_for_host(api: *const sqlite3_api_routines, text: &str) -> *mut c_char {
    if api.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: the table is not null. Older ones are shorter, so this must not make a reference to the
    // whole table, but every version has this field.
    let malloc = unsafe { (*api).malloc };
    let size = text
        .len()
        .checked_add(1)
        .and_then(|size| c_int::try_from(size).ok());
    let (Some(malloc), Some(size)) = (malloc, size) else {
        return std::ptr::null_mut();
    };
    // SAFETY: this is sqlite3_malloc, which takes any size.
    let copy = unsafe { malloc(size) }.cast::<u8>();
    if !copy.is_null() {
        // SAFETY: the copy has room for the text and a zero, and is new, so it cannot overlap.
        unsafe { copy.copy_from_nonoverlapping(text.as_ptr(), text.len()) };
        // SAFETY: as above.
        let end = unsafe { copy.add(text.len()) };
        // SAFETY: as above.
        unsafe { end.write(0) };
    }
    copy.cast()
}

impl From<SqliteSource> for FactsSqliteSource {
    fn from(source: SqliteSource) -> Self {
        match source {
            SqliteSource::Bundled => Self::FactsSqliteBundled,
            SqliteSource::Host => Self::FactsSqliteHost,
        }
    }
}

impl From<SqliteVersion> for FactsSqliteVersion {
    /// Every version that SQLite can report fits.
    fn from(version: SqliteVersion) -> Self {
        Self {
            packed: version.major << FACTS_SQLITE_VERSION_MAJOR_SHIFT
                | version.minor << FACTS_SQLITE_VERSION_MINOR_SHIFT
                | version.patch,
        }
    }
}

impl From<UseBundledError> for Failure {
    fn from(error: UseBundledError) -> Self {
        match error {
            UseBundledError::HostChosen => Self::new(
                FactsErrorCode::FactsErrorSqliteAlreadyChosen,
                "The engine already uses the SQLite of this program",
            ),
            UseBundledError::HostRefused(too_old) => too_old.into(),
            UseBundledError::Unusable(error) => Self::internal(error.to_string()),
        }
    }
}

impl From<ConnectHostError> for Failure {
    fn from(error: ConnectHostError) -> Self {
        match error {
            ConnectHostError::InvalidTable => {
                Self::invalid_argument("`api` is not the table of an SQLite")
            }
            ConnectHostError::AnotherChosen => Self::new(
                FactsErrorCode::FactsErrorSqliteAlreadyChosen,
                "The engine already uses another copy of SQLite",
            ),
            ConnectHostError::TooOld(too_old) => too_old.into(),
            ConnectHostError::Unusable(error) => Self::internal(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_parts_do_not_overlap() {
        for number in [3_055_004, 3_999_999, i32::MAX] {
            let version = SqliteVersion::from_number(number);
            let packed = FactsSqliteVersion::from(version).packed;
            let unpacked = SqliteVersion {
                major: packed >> FACTS_SQLITE_VERSION_MAJOR_SHIFT,
                minor: packed >> FACTS_SQLITE_VERSION_MINOR_SHIFT & FACTS_SQLITE_VERSION_PART_MASK,
                patch: packed & FACTS_SQLITE_VERSION_PART_MASK,
            };
            assert_eq!(unpacked, version);
        }
    }

    #[test]
    fn missing_pointers_are_refused() {
        let mut source = MaybeUninit::uninit();
        let mut version = MaybeUninit::uninit();
        let mut error = MaybeUninit::uninit();
        let codes = [
            facts_sqlite_info(None, Some(&mut version), Some(&mut error)),
            facts_sqlite_info(Some(&mut source), None, Some(&mut error)),
            facts_sqlite_info(Some(&mut source), Some(&mut version), None),
            facts_use_bundled_sqlite(None),
        ];
        assert_eq!(codes, [FactsErrorCode::FactsErrorInvalidArgument; 4]);
    }
}

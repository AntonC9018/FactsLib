use std::ffi::c_int;

use facts_sqlite_init::sqlite3_api_routines;

/// A table that can only tell its version.
pub(crate) fn fake_host(version: unsafe extern "C" fn() -> c_int) -> sqlite3_api_routines {
    // SAFETY: every field is an optional function, so zeros mean `None`.
    let mut api: sqlite3_api_routines = unsafe { std::mem::zeroed() };
    api.libversion_number = Some(version);
    api
}

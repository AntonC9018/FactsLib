//! The choice lasts for the whole process, so each test has its own file.

mod common;

use std::ffi::c_int;

use facts_sqlite_init::{
    ConnectHostError, SqliteInfo, SqliteSource, SqliteVersion, connect_host, info, use_bundled,
};

unsafe extern "C" fn version() -> c_int {
    3_055_000
}

#[test]
fn the_bundled_copy_stays_chosen() {
    assert_eq!(info(), Ok(None));
    // SAFETY: null is allowed.
    let invalid = unsafe { connect_host(std::ptr::null_mut()) };
    assert_eq!(invalid, Err(ConnectHostError::InvalidTable));

    assert_eq!(use_bundled(), Ok(()));
    assert_eq!(use_bundled(), Ok(()));
    let mut host = common::fake_host(version);
    // SAFETY: the table is valid.
    let connected = unsafe { connect_host(&raw mut host) };
    assert_eq!(connected, Err(ConnectHostError::AnotherChosen));

    let bundled = SqliteInfo {
        source: SqliteSource::Bundled,
        version: SqliteVersion::from_number(3_055_000),
    };
    assert_eq!(info(), Ok(Some(bundled)));
    let sum: i64 = rusqlite::Connection::open_in_memory()
        .unwrap()
        .query_row("SELECT 40 + 2", [], |row| row.get(0))
        .unwrap();
    assert_eq!(sum, 42);
}

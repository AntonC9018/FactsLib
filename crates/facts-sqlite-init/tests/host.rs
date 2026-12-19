//! The choice lasts for the whole process, so each test has its own file.

mod common;

use std::ffi::c_int;

use facts_sqlite_init::{
    ConnectHostError, SqliteInfo, SqliteSource, SqliteVersion, UseBundledError, connect_host, info,
    use_bundled,
};

unsafe extern "C" fn version() -> c_int {
    3_056_000
}

#[test]
fn the_first_copy_of_the_host_stays_chosen() {
    let mut first = common::fake_host(version);
    let mut second = common::fake_host(version);
    let connect = |table| {
        // SAFETY: both tables are valid and live until the end of the test.
        unsafe { connect_host(table) }
    };
    assert_eq!(connect(&raw mut first), Ok(()));
    assert_eq!(connect(&raw mut first), Ok(()));
    assert_eq!(
        connect(&raw mut second),
        Err(ConnectHostError::AnotherChosen)
    );
    assert_eq!(use_bundled(), Err(UseBundledError::HostChosen));

    let host = SqliteInfo {
        source: SqliteSource::Host,
        version: SqliteVersion::from_number(3_056_000),
    };
    assert_eq!(info(), Ok(Some(host)));
}

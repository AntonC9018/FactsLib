//! The choice lasts for the whole process, so each test has its own file.

mod common;

use std::ffi::c_int;

use facts_sqlite_init::{
    ConnectHostError, SqliteTooOld, SqliteVersion, UseBundledError, connect_host, info, use_bundled,
};

unsafe extern "C" fn version() -> c_int {
    3_054_999
}

#[test]
fn an_old_host_is_refused_for_good() {
    let too_old = SqliteTooOld {
        found: SqliteVersion::from_number(3_054_999),
        required: SqliteVersion::from_number(3_055_000),
    };
    let mut host = common::fake_host(version);
    for _ in 0..2 {
        // SAFETY: the table is valid.
        let connected = unsafe { connect_host(&raw mut host) };
        assert_eq!(connected, Err(ConnectHostError::TooOld(too_old)));
    }
    assert_eq!(info(), Err(too_old));
    assert_eq!(use_bundled(), Err(UseBundledError::HostRefused(too_old)));
}

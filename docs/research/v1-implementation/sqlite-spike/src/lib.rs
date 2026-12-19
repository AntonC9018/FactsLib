use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::sync::atomic::{AtomicU8, Ordering};

use rusqlite::functions::FunctionFlags;
use rusqlite::{ffi, Connection};

const MODE_UNINIT: u8 = 0;
const MODE_BUNDLED: u8 = 1;
const MODE_HOST_SUPPLIED: u8 = 2;

static SQLITE_MODE: AtomicU8 = AtomicU8::new(MODE_UNINIT);

extern "C" {
    fn facts_bundled_sqlite_api() -> *mut ffi::sqlite3_api_routines;
}

unsafe fn set_err_msg(pz_err_msg: *mut *mut c_char, msg: &str) {
    if pz_err_msg.is_null() {
        return;
    }
    if let Ok(c_msg) = CString::new(msg) {
        let bytes = c_msg.as_bytes_with_nul();
        let buf = ffi::sqlite3_malloc(bytes.len() as c_int) as *mut c_char;
        if !buf.is_null() {
            std::ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), buf, bytes.len());
            *pz_err_msg = buf;
        }
    }
}

/// SQLite loadable extension entry point used by a host (e.g. Microsoft.Data.Sqlite
/// via `LoadExtension`) to supply its `sqlite3_api_routines` table to the engine.
///
/// # Safety
/// Must be called by SQLite's extension loader with a valid `p_api` pointer.
#[no_mangle]
pub unsafe extern "C" fn sqlite3_facts_init(
    _db: *mut ffi::sqlite3,
    pz_err_msg: *mut *mut c_char,
    p_api: *mut ffi::sqlite3_api_routines,
) -> c_int {
    if p_api.is_null() {
        return ffi::SQLITE_ERROR;
    }

    match SQLITE_MODE.compare_exchange(
        MODE_UNINIT,
        MODE_HOST_SUPPLIED,
        Ordering::SeqCst,
        Ordering::SeqCst,
    ) {
        Ok(_) => {
            if let Err(err) = ffi::rusqlite_extension_init2(p_api) {
                SQLITE_MODE.store(MODE_UNINIT, Ordering::SeqCst);
                if let Some(malloc_fn) = (*p_api).malloc {
                    if let Ok(c_msg) = CString::new(format!("rusqlite_extension_init2 failed: {err}")) {
                        let bytes = c_msg.as_bytes_with_nul();
                        let buf = malloc_fn(bytes.len() as c_int) as *mut c_char;
                        if !buf.is_null() && !pz_err_msg.is_null() {
                            std::ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), buf, bytes.len());
                            *pz_err_msg = buf;
                        }
                    }
                }
                return ffi::SQLITE_ERROR;
            }
            ffi::SQLITE_OK_LOAD_PERMANENTLY
        }
        Err(MODE_HOST_SUPPLIED) => {
            // Re-initialized by host on another connection: keep permanent.
            ffi::SQLITE_OK_LOAD_PERMANENTLY
        }
        Err(MODE_BUNDLED) => {
            set_err_msg(
                pz_err_msg,
                "facts_spike_engine already initialized in bundled SQLite mode",
            );
            ffi::SQLITE_MISUSE
        }
        Err(_) => ffi::SQLITE_ERROR,
    }
}

/// Initializes the engine using its statically linked bundled SQLite via the same
/// `sqlite3_api_routines` function-pointer table.
#[no_mangle]
pub extern "C" fn facts_init_bundled() -> c_int {
    match SQLITE_MODE.compare_exchange(
        MODE_UNINIT,
        MODE_BUNDLED,
        Ordering::SeqCst,
        Ordering::SeqCst,
    ) {
        Ok(_) => unsafe {
            let p_api = facts_bundled_sqlite_api();
            if ffi::rusqlite_extension_init2(p_api).is_err() {
                SQLITE_MODE.store(MODE_UNINIT, Ordering::SeqCst);
                return -1;
            }
            0
        },
        Err(MODE_BUNDLED) => 0,
        Err(MODE_HOST_SUPPLIED) => -2,
        Err(_) => -3,
    }
}

/// Returns current mode: 0 = uninit, 1 = bundled, 2 = host-supplied.
#[no_mangle]
pub extern "C" fn facts_sqlite_mode() -> c_int {
    SQLITE_MODE.load(Ordering::SeqCst) as c_int
}

/// Writes `sqlite3_libversion()` (invoked through the function-pointer table) into `buf`.
///
/// # Safety
/// `buf` must be valid for `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn facts_sqlite_version(buf: *mut c_char, cap: c_int) -> c_int {
    if buf.is_null() || cap <= 0 || SQLITE_MODE.load(Ordering::SeqCst) == MODE_UNINIT {
        return -1;
    }
    let ver = CStr::from_ptr(ffi::sqlite3_libversion());
    let bytes = ver.to_bytes_with_nul();
    if bytes.len() > cap as usize {
        return -2;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr().cast::<c_char>(), buf, bytes.len());
    (bytes.len() - 1) as c_int
}

/// Returns 1 if `sqlite3_compileoption_used(opt)` is true via the active table, 0 if
/// false, or negative on error/uninit.
///
/// # Safety
/// `opt` must be a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn facts_sqlite_has_compile_option(opt: *const c_char) -> c_int {
    if opt.is_null() || SQLITE_MODE.load(Ordering::SeqCst) == MODE_UNINIT {
        return -1;
    }
    ffi::sqlite3_compileoption_used(opt)
}

/// Opens a new connection to `db_path` (via `sqlite3_open_v2` in the function-pointer
/// table), enables WAL mode, creates `rust_facts`, registers scalar function
/// `facts_double`, inserts a row using `facts_double(input)`, and sums `host_notes`
/// if present. Writes `facts_double(input) + host_sum` into `*out_value`.
///
/// # Safety
/// `db_path` must be a valid NUL-terminated UTF-8 string; `out_value` must be non-null.
#[no_mangle]
pub unsafe extern "C" fn facts_engine_smoke_test(
    db_path: *const c_char,
    input: i64,
    out_value: *mut i64,
) -> c_int {
    if db_path.is_null() || out_value.is_null() {
        return -1;
    }
    if SQLITE_MODE.load(Ordering::SeqCst) == MODE_UNINIT {
        return -2;
    }

    let path = match CStr::from_ptr(db_path).to_str() {
        Ok(s) => s,
        Err(_) => return -3,
    };

    match run_smoke(path, input) {
        Ok(val) => {
            *out_value = val;
            0
        }
        Err(e) => {
            eprintln!("[rust] facts_engine_smoke_test error: {e}");
            -4
        }
    }
}

fn run_smoke(path: &str, input: i64) -> rusqlite::Result<i64> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA busy_timeout=5000;
         CREATE TABLE IF NOT EXISTS rust_facts (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             val INTEGER NOT NULL,
             label TEXT NOT NULL
         );",
    )?;

    conn.create_scalar_function(
        "facts_double",
        1,
        FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let x: i64 = ctx.get(0)?;
            Ok(x * 2)
        },
    )?;

    conn.execute(
        "INSERT INTO rust_facts (val, label) VALUES (facts_double(?1), 'from_rust')",
        [input],
    )?;

    let rust_last: i64 =
        conn.query_row("SELECT facts_double(?1)", [input], |row| row.get(0))?;

    let host_table_exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='host_notes')",
        [],
        |row| row.get(0),
    )?;

    let host_sum: i64 = if host_table_exists {
        conn.query_row("SELECT COALESCE(SUM(num), 0) FROM host_notes", [], |row| {
            row.get(0)
        })?
    } else {
        0
    };

    Ok(rust_last + host_sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_mode_opens_writes_reads_and_runs_scalar_fn() {
        assert_eq!(facts_init_bundled(), 0);
        assert_eq!(facts_sqlite_mode(), MODE_BUNDLED as i32);

        let mut buf = [0 as c_char; 64];
        let len = unsafe { facts_sqlite_version(buf.as_mut_ptr(), buf.len() as c_int) };
        assert!(len > 0);
        let ver = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().unwrap();
        assert!(ver.starts_with("3."), "unexpected version: {ver}");

        let db_path = std::env::temp_dir().join(format!(
            "facts_spike_bundled_{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&db_path);
        let c_path = CString::new(db_path.to_str().unwrap()).unwrap();

        let mut out_val: i64 = 0;
        let rc = unsafe { facts_engine_smoke_test(c_path.as_ptr(), 21, &mut out_val) };
        assert_eq!(rc, 0);
        assert_eq!(out_val, 42);

        let conn = Connection::open(&db_path).unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM rust_facts WHERE val = 42", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);

        drop(conn);
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
    }

    #[cfg(feature = "modern_sqlite")]
    #[test]
    fn modern_sqlite_rejects_older_host_version() {
        unsafe extern "C" fn fake_libversion_number() -> c_int {
            3_040_000
        }

        let mut fake_api: ffi::sqlite3_api_routines = unsafe { std::mem::zeroed() };
        fake_api.libversion_number = Some(fake_libversion_number);

        let err = unsafe { ffi::rusqlite_extension_init2(&mut fake_api) }.unwrap_err();
        assert_eq!(
            err,
            ffi::InitError::VersionMismatch {
                compile_time: 3_049_001,
                runtime: 3_040_000,
            }
        );
    }

    #[cfg(not(feature = "modern_sqlite"))]
    #[test]
    fn legacy_bindings_accept_sqlite_3_14() {
        assert_eq!(ffi::SQLITE_VERSION_NUMBER, 3_014_000);
    }
}

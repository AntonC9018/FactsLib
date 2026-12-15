Verdict: Not blocked

# Host-Supplied SQLite via `sqlite3_api_routines`

Spike verifying whether a Rust core using `rusqlite` with `loadable_extension` can accept a
host-supplied `sqlite3_api_routines` function-pointer table (from `Microsoft.Data.Sqlite` /
`SQLitePCLRaw` or bundled SQLite fallback), open its own connections, and share a WAL-mode database
without linking two active copies of SQLite into one process.

All claims below were tested in working code in [spike](host-supplied-sqlite/spike) and checked
against primary sources:

- `rusqlite` `0.35.0` and `libsqlite3-sys` `0.33.0` source
  ([GitHub](https://github.com/rusqlite/rusqlite))
- SQLite Run-Time Loadable Extensions ([loadext.html][sqlite-loadext]) and How To Corrupt An
  SQLite Database File §2.2 ([howtocorrupt.html][sqlite-corrupt])
- Microsoft `Microsoft.Data.Sqlite` `10.0.9` Extensions docs
  ([learn.microsoft.com][ms-ext]) and `SQLitePCLRaw` `2.1.11` (`bundle_e_sqlite3`, `core`)

[sqlite-loadext]: https://sqlite.org/loadext.html
[sqlite-corrupt]: https://sqlite.org/howtocorrupt.html#multiple_copies_of_sqlite_linked_into_the_same_application
[ms-ext]: https://learn.microsoft.com/en-us/dotnet/standard/data/sqlite/extensions

---

## Summary of What Worked vs. Did Not

- **1. Own connections & scalar functions (`Worked`):** `Connection::open`, WAL, DDL/DML, and
  `create_scalar_function` all dispatch through `__SQLITE3_*` atomics after
  `rusqlite_extension_init2`.
- **2. `.NET` `Microsoft.Data.Sqlite` + shared WAL (`Worked`):** `SqliteConnection.LoadExtension` on
  `:memory:` passed the `e_sqlite3` `3.49.1` table (`ENABLE_MATH_FUNCTIONS=1`); `.NET` and Rust
  shared one WAL file cleanly.
- **3. Single binary for bundled default + host-supplied (`Worked`):** Compiling `sqlite3.c` hidden
  inside `facts_spike_engine` (`cdylib`) while `rusqlite` uses `loadable_extension` ran both modes
  from one `.so` (`nm -D` showed zero leaked `sqlite3_*` symbols).
- **4. Min SQLite version & `rusqlite` API limits (`Caveat`):** Enabling `rusqlite/modern_sqlite`
  locks the minimum host SQLite to `3.49.1` (`SQLITE_VERSION_NUMBER = 3049001`), rejecting older
  hosts at init time.

---

## 1. Opening Engine Connections via `sqlite3_api_routines`

**Worked.** Under `libsqlite3-sys` `0.33.0` with `feature = "loadable_extension"`,
`build.rs` (`mod loadable_extension`, lines 650–813) parses `sqlite3_api_routines` from
`sqlite3ext.h` and generates a `pub unsafe fn sqlite3_<name>(...)` wrapper per field backed by a
`static __SQLITE3_<NAME>: AtomicPtr<()>`. Calling `ffi::rusqlite_extension_init2(p_api)` populates
those atomics once.

`rusqlite::Connection::open` / `Connection::open_with_flags` (`src/inner_connection.rs`, lines
65–124 and 419–445) is **not** `#[cfg]`-gated out under `loadable_extension`. Opening a new
connection invokes:

- `sqlite3_threadsafe`, `sqlite3_mutex_alloc`, `sqlite3_mutex_free`
  (`ensure_safe_sqlite_threading_mode`)
- `sqlite3_open_v2`, `sqlite3_extended_result_codes`, `sqlite3_busy_timeout`, `sqlite3_close`

All of these exist in `sqlite3_api_routines` (verified in both `bindgen_3.14.0_ext.rs` and
`bindgen_bundled_version_ext.rs`). The engine is **not** limited to the `db` handle SQLite passes
into `sqlite3_<name>_init`: in the spike, `sqlite3_facts_init` ignores `db`, calls
`ffi::rusqlite_extension_init2(p_api)`, and returns `SQLITE_OK_LOAD_PERMANENTLY`. Even after the
host closes the initialization connection, Rust opens its own `Connection::open(path)` connections,
configures WAL mode, creates tables, reads/writes rows, and registers the scalar SQL function
`facts_double` via `conn.create_scalar_function`.

---

## 2. Supplying the Table from `.NET` (`Microsoft.Data.Sqlite`)

**Worked.** `Microsoft.Data.Sqlite` `10.0.9` depends on `SQLitePCLRaw.bundle_e_sqlite3` `2.1.11`
(runtime SQLite `3.49.1` observed; `SQLitePCLRaw.lib.e_sqlite3` `2.1.14` also exports
`sqlite3_load_extension` and `sqlite3_enable_load_extension` without `SQLITE_OMIT_LOAD_EXTENSION`).

In [Program.cs](host-supplied-sqlite/spike/dotnet-host/Program.cs), the `.NET` host:

1. Loads the engine via `NativeLibrary.Load` for P/Invoke.
2. Opens a throwaway `new SqliteConnection("Data Source=:memory:")` and calls
   `initConn.LoadExtension(enginePath, "sqlite3_facts_init")`, then closes and disposes `initConn`.
   Because `sqlite3_facts_init` returns `SQLITE_OK_LOAD_PERMANENTLY` (per
   [sqlite.org/loadext.html](https://sqlite.org/loadext.html)), SQLite does not `dlclose` the
   library when `initConn` closes. (`LoadExtension` worked without a separate `EnableExtensions()`
   call, matching `Microsoft.Data.Sqlite`'s `SqliteConnection.LoadExtension` implementation.)
3. Opens a WAL-mode `SqliteConnection` on a temp file, writes to `host_notes`, calls Rust's
   `facts_engine_smoke_test` while the `.NET` connection remains open, and both `.NET` and Rust
   interleave reads and writes on the same file without `SQLITE_BUSY` or lock interference.
4. Verifies `facts_sqlite_has_compile_option("ENABLE_MATH_FUNCTIONS") == 1`, proving Rust executed
   `e_sqlite3` (`ENABLE_MATH_FUNCTIONS` is enabled in `e_sqlite3`, absent in the spike's bundled
   `sqlite3.c` where the same check returned `0`).

### Host-Side Constraints Found

- **Path resolution:** `sqlite3_load_extension` calls the OS loader (`dlopen` / `LoadLibrary`)
  directly rather than .NET's `NativeLibrary` probing ([Microsoft Extensions docs][ms-ext]).
  Passing the exact resolved native library path to `LoadExtension` ensures the OS returns the
  same loaded DSO instance that P/Invoke calls use, so `sqlite3_facts_init` initializes the same
  `__SQLITE3_*` statics.
- **No non-extension accessor in `SQLitePCLRaw`:** `sqlite3Apis` is `static const` inside
  `sqlite3.c` (not an exported symbol), and `SQLitePCLRaw.core` `2.1.11` exposes
  `sqlite3_load_extension` / `sqlite3_enable_load_extension` but not `sqlite3_auto_extension` or a
  `sqlite3_api_routines*` getter. Hosts built with `SQLITE_OMIT_LOAD_EXTENSION` (common on iOS and
  sandboxed mobile builds) cannot supply the table via `LoadExtension`.
- **SQLCipher:** `SQLitePCLRaw.bundle_e_sqlcipher` is legacy in SQLitePCLRaw `2.1.x` and dropped
  in `3.0`. On desktop SQLCipher builds with extension loading enabled, `LoadExtension` supplies
  `p_api`, **but** because Rust opens its own `sqlite3*` connections via `sqlite3_open_v2`, the
  encryption key (`PRAGMA key = ...`) must be applied on every connection Rust opens.

---

## 3. One Engine Binary Supporting Both Modes at Runtime

**Worked.** In `libsqlite3-sys` `0.33.0` (`build.rs`, lines 50–53), `cfg!(feature =
"loadable_extension")` short-circuits before `cfg!(feature = "bundled")`, so `libsqlite3-sys`
itself never compiles `sqlite3.c` when `loadable_extension` is active.

However, one `cdylib` crate (`facts_spike_engine`) **can** support both modes in a single binary:

1. `rusqlite` enables `loadable_extension`, so every Rust call goes through `__SQLITE3_*` atomics.
2. `build.rs` compiles `c/bundled_sqlite.c` via `cc` with `-DSQLITE_CORE=1` and hidden symbol
   visibility (`-fvisibility=hidden` and `SQLITE_API=__attribute__((visibility("hidden")))` on
   Unix; no `dllexport` on Windows). `bundled_sqlite.c` `#include`s `sqlite3.c` and returns
   `&sqlite3Apis` from a hidden helper `facts_bundled_sqlite_api()`.
3. `facts_init_bundled()` feeds `&sqlite3Apis` into `ffi::rusqlite_extension_init2`.
4. `sqlite3_facts_init` feeds the host's `p_api` into `ffi::rusqlite_extension_init2`. An `AtomicU8`
   state (`UNINIT` / `BUNDLED` / `HOST_SUPPLIED`) ensures the modes cannot be mixed in one process.

When the host supplies SQLite, the bundled `sqlite3.c` symbols are hidden (`nm -D` confirmed zero
`sqlite3_*` exports) and **never called**, so only one copy of SQLite ever opens files or manages
POSIX advisory locks. Running the exact same `libfacts_spike_engine.so` from `HostSpike` in two
processes passed both `host` (`mode=2`, `ENABLE_MATH_FUNCTIONS=1`) and `bundled` (`mode=1`,
`ENABLE_MATH_FUNCTIONS=0`).

### Alternative Options If Binary Size Matters

- **Companion `libfacts_sqlite` loaded via `dlopen`:** Keep `libfacts_engine` pure
  `loadable_extension` (~no SQLite code inside) and load a companion `libfacts_sqlite` on demand
  when the host supplies neither a table nor a library path. Avoids ~1.5 MB static `sqlite3.c`
  in `libfacts_engine` at the cost of shipping two native files.
- **Host-supplied `dlopen` path:** A host using a standard system `libsqlite3.so` could pass a
  library path, though obtaining `sqlite3_api_routines*` from an arbitrary `libsqlite3.so`
  requires calling `sqlite3_auto_extension` + opening an `:memory:` connection (unlike
  `LoadExtension`, which receives `p_api` directly).
- **Two builds / feature flags:** Separate `bundled` vs `loadable_extension` builds if shipping
  two artifacts is acceptable.

---

## 4. Minimum SQLite Version and `rusqlite` API Limitations

### Minimum Version Trap (`modern_sqlite`)

`ffi::rusqlite_extension_init2` enforces:

```rust
if SQLITE_VERSION_NUMBER > version {
    return Err(crate::InitError::VersionMismatch {
        compile_time: SQLITE_VERSION_NUMBER,
        runtime: version,
    });
}
```

- **With `rusqlite/modern_sqlite` (which pulls `libsqlite3-sys/bundled_bindings`):**
  `SQLITE_VERSION_NUMBER` in `libsqlite3-sys` `0.33.0` is **`3049001` (`3.49.1`)**. Any host
  shipping an older SQLite (e.g., `Microsoft.Data.Sqlite` `8.0.x` / `SQLitePCLRaw` `2.1.6`–`2.1.10`
  with SQLite `3.42`–`3.46`, `e_sqlcipher` `2.1.x`, or older system `libsqlite3`) fails
  initialization with `InitError::VersionMismatch`. Verified in the spike's
  `modern_sqlite_rejects_older_host_version` test (`3040000` rejected).
- **Without `modern_sqlite` (and without `buildtime_bindgen`):** `libsqlite3-sys` uses
  `bindgen-bindings/bindgen_3.14.0_ext.rs`, where `SQLITE_VERSION_NUMBER` is **`3014000`
  (`3.14.0`)**, verified with `cargo test --no-default-features`.
- **Middle ground:** Enable `buildtime_bindgen` against a curated `sqlite3ext.h` at the desired
  floor (e.g., `3.35.0` or `3.37.0`) if FactsLib wants newer `rusqlite` APIs without requiring
  `3.49.1`.

### `rusqlite` API Limitations in `loadable_extension` Mode

1. **Disabled by `#[cfg(not(feature = "loadable_extension"))]` (`rusqlite` `0.35.0`):**
   - `rusqlite::auto_extension` (`src/lib.rs:101`) — `sqlite3_auto_extension` is not in
     `sqlite3_api_routines`.
   - `rusqlite::trace::config_log` (`src/trace.rs:28`) — `sqlite3_config` is not in
     `sqlite3_api_routines`.
2. **Omitted in `libsqlite3-sys` `build.rs` (lines 682–721):**
   - All UTF-16 (`*16*`) functions, `va_list` functions (`vmprintf`, `xvsnprintf`, `str_vappendf`),
     variadic functions except `db_config`, `log`, and `vtab_config`, and deprecated APIs
     (`aggregate_count`, `expired`, `global_recover`, `thread_cleanup`, `transfer_bindings`,
     `create_collation`, `create_function`, `create_module`, `prepare`, `close_v2`).
3. **Omitted if `modern_sqlite` is disabled (`--no-default-features`):**
   - `TransactionState` / `Connection::transaction_state` (`3.37.0`), `Connection::db_name`
     (`3.39.0`), `Connection::is_interrupted` (`3.41.0`), `Statement::is_explain` (`3.28.0`),
     `Error::SqlInputError` / error offsets (`3.38.0`), `Error::InvalidDatabaseIndex` (`3.39.0`),
     newer `DbConfig` variants (`3.28.0`+), `prepare_v3` / `changes64` / `total_changes64` (falls
     back to `prepare_v2`, `changes`, `total_changes`), and features depending on `modern_sqlite`
     (`array`, `serialize`, `window`).
4. **Silent `NULL` slots -> runtime panic:** `rusqlite_extension_init2` skips `None` pointers in
   `p_api` (except `libversion_number`); calling a wrapper whose host SQLite omitted that feature
   (e.g., `session`, `preupdate_hook`, `column_metadata`) panics with
   `"SQLite API not initialized or SQLite feature omitted"`.
5. **Process-global table:** `__SQLITE3_*` statics are global per loaded engine DSO, so one
   process cannot bind the engine to two different SQLite providers concurrently.

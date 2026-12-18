---
status: accepted
---

# Cheap integrity checks, recovery from unreadable rows and a fail-fast C ABI

Only the engine is supposed to write its `facts_*` tables, but if a foreign writer or disk fault
damages rows or schema, the engine survives without crashing or silently deleting downstream
outputs. Cheap checks run continuously, an explicit `FullCheck` runs slow checks on request, and
broken rows become unreadable rather than missing. Across the C ABI, every call validates its
inputs up front through generational handles and returns a structured 32-bit error code without
touching storage on failure.

## Considered Options

- **Block foreign writes with SQLite triggers**: slows every engine write to guard against rare
  direct edits, and still cannot stop disk corruption.
- **Rebuild all derived data on any bad row**: simple, but one damaged row reruns expensive work
  such as OCR across the whole pipeline.
- **Treat a broken row as missing (retracted)**: causes downstream consumers to rerun and orphan or
  delete published outputs because one row could not be decoded.
- **Repair broken rows in place**: guessing whether a readable value or its fingerprint is wrong
  risks silently accepting corrupted data.
- **Raw opaque pointers and thread-local errors in the C ABI**: idiomatic in C, but use-after-close
  crashes non-C# hosts and thread-local errors break easily across C# `async`/`await`.
- **Reject concurrent calls on one engine handle**: forces every host to build its own lock around
  the engine just to read from a UI thread during a run.

## Consequences

- **Table ownership**: the engine names all its tables, views and indexes with the prefix `facts_`.
  Everything else in a shared SQLite file belongs to the host and is ignored. The host may add its
  own non-`facts_` indexes to engine tables.
- **Cheap checks while running**: on open, compare the real tables, columns and indexes with the
  saved declarations; enforce `NOT NULL`, `UNIQUE` and `CHECK` constraints in the tables; on read,
  catch SQLite page errors, decode failures and missing pointed-to rows; on hand-out to the host,
  rehash each readable value and compare it with its stored fingerprint.
- **Full check on request (`FullCheck`)**: runs `PRAGMA integrity_check`, rehashes every row and
  checks all references (`foreign_key_check` plus an engine pass over its pointers). It reports
  every problem and recovers using the same rules as the running checks.
- **Marks for unreadable rows**: the check that finds a broken row saves a mark naming it, in its
  own short transaction. Staleness and blocking read the marks, since a frontier query compares
  fingerprints and would not notice a damaged long value itself. A claim checks the values before it
  records attempts, and drops the jobs that would read a broken one. A mark stops counting once a
  valid row replaces the one it names; `FullCheck` removes marks of rows that are valid again.
- **Unreadable rows (reported as drift records)**: a broken row is never treated as retracted, so
  nothing downstream is orphaned or deleted:
  - a broken derived fact makes its job stale and rerun while consumers wait;
  - a broken input fact is reported while consumers wait for a new version (such as the next
    rescan);
  - a broken manual entry is reported while consumers wait for the user to enter it again, restore
    it or withdraw it; jobs underneath run as usual;
  - a broken attempt or observation makes its job stale and rerun while its outputs stay current;
  - broken saved declarations fail open and are rewritten by `Migrate`, and lost historical
    declaration or rule versions make affected observations unreadable so those jobs rerun.
- **Schema mismatches and `Migrate`**: `Migrate` recreates a missing engine index (duplicate rows
  become unreadable) and recreates a missing engine table or column empty (lost rows become
  unreadable). An extra column or changed column type in a `facts_*` table fails open naming the
  column, and `Migrate` refuses to drop it. `Migrate` runs in one transaction (rolling back on
  error or crash), refuses to start while any partition has an open run (checked via run lock
  files) and leaves existing rows and unrelated jobs untouched when adding declarations.
- **Damaged database files and out-of-scope edits**: SQLite page corruption fails clearly with a
  damaged-storage code and `FullCheck` lists the damaged tables; recovery is via backup or
  recreating the database. Deliberate edits that keep values and fingerprints consistent are out of
  scope: an edited input works as a change, and an edited derived fact acts like an unrecorded
  manual entry until its job's inputs change.
- **Fail-fast C ABI validation**: every call validates all arguments and buffers up front (never
  deferred to `Finish`) and leaves storage and buffers unchanged on failure. Malformed buffers
  (null pointer with non-zero length, invalid UTF-8, truncated or trailing bytes, unknown tags)
  return invalid argument and never panic; non-null dangling pointers or lengths larger than the
  caller's allocation are out of scope (caller contract). Results that do not fit the claim (wrong
  job id, second result for the same job, after `Finish`, undeclared output kind, wrong property
  type, missing key, unknown query id) fail at the call; a second result is an error, not a
  replacement.
- **Error codes, panics and C# exceptions**: every C ABI function returns a 32-bit error code (`0`
  is success; bit 31 flags an internal engine bug, bits 16–23 name the category, bits 0–15 name the
  subcode) and returns results and rich error details via out-parameters. Codes are append-only
  once publicly released (retired codes are never reused; the ABI may break freely before public
  release), with foreseen v1 subcodes listed up front. Rust panics are caught at the ABI, return an
  internal error code and poison that engine handle until reopened; storage stays consistent. In
  v1, C# maps failures to standard exceptions (`ArgumentException`, `ObjectDisposedException`,
  `OperationCanceledException`, `InvalidOperationException`) and `FactsException` with `Code`.
- **Generational handles, threads and re-entrancy**: the C ABI hands out generational integer
  handles (`u64` slot + generation; wrapped in `SafeHandle` in C#), so use-after-close,
  double-close, bogus ids and leftover `Run`/`Chunk` handles after closing the engine fail cleanly.
  Each handle, and each saved run or attempt id, is its own one-field C struct, so passing a run as
  a chunk does not compile. Rows, properties and other positions stay plain integers, since hosts
  loop over them and calculate with them.
  Handles are thread-safe: chunk recording is lock-isolated from SQLite, database calls serialize
  safely, `Cancel` is lock-free and `Close` invalidates the handle immediately and waits for
  in-flight calls before closing files. Re-entrant calls from inside a host function (ADR 0023) or
  custom storage callback (ADR 0008) fail immediately with wrong state instead of deadlocking.
- **Opaque objects**: data, rows, declarations, options and errors are opaque objects behind
  pointers that the caller frees, read and filled through small functions. Besides the handles,
  only a text, a hash, a file's stamp and plain counts are visible structs. So the layout can
  change without breaking a host, and a wrong row or type is an error code. They are pointers
  rather than handles because a host reads them value by value. Using one after freeing it is out
  of scope, like any dangling pointer; C# prevents it by freeing data only when nothing refers to
  it.
- **Testing**: `cargo test` runs deterministic SQLite file and row corruption tests, storage-trait
  fault injection (failing on the Nth write to verify rollback), ABI/callback/panic/concurrency
  tests and bounded `proptest` over call sequences and row edits. Coverage-guided `cargo-fuzz`
  targets over C ABI decoders and entry points run on demand and in short CI smoke-runs; custom
  SQLite VFS fault injection is skipped in v1.

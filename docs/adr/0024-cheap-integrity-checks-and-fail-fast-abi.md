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
- **Treat a broken row as missing (retracted)**: downstream consumers rerun and orphan or delete
  published outputs because one row could not be decoded.
- **Repair broken rows in place**: guessing whether a readable value or its fingerprint is wrong
  risks silently accepting corrupted data.
- **Raw opaque pointers and thread-local errors in the C ABI**: idiomatic in C, but use-after-close
  crashes non-C# hosts and thread-local errors break easily across C# `async`/`await`.
- **Reject concurrent calls on one engine handle**: forces every host to build its own lock around
  the engine just to read from a UI thread during a run.

- **An error object that the engine allocates**: has no limit on its size, but needs a double
  pointer and a call to free it, which is easily forgotten.

## Consequences

- Every fallible function returns its code. The caller creates the `FactsError` that tells more, so
  nothing has to be freed. Its size is fixed: the data of an error is at most 64 bytes of numbers,
  and long text is cut off. A released member of its union never changes. An error that needs more
  data gets a new code and a new member.
- Validation is never deferred to `Finish`. Dangling pointers and lengths larger than the caller's
  allocation are out of scope: they are the caller's contract. A second result is an error, not a
  replacement.
- Error codes are append-only once the ABI is public, and retired codes are never reused. Before
  that the ABI may break freely. The foreseen v1 subcodes are listed up front. A Rust panic is
  caught at the ABI, returns an internal error code and poisons that engine handle until
  reopened.
- Handles are a `u64` of slot and generation, wrapped in `SafeHandle` in C#. Rows, properties and
  other positions stay plain integers, since hosts loop over them and calculate with them.
- Chunk recording is lock-isolated from SQLite, database calls serialize safely, `Cancel` is
  lock-free and `Close` invalidates the handle at once. Re-entrant calls from a host function
  (ADR 0023) or a custom storage callback (ADR 0008) fail with wrong state instead of deadlocking.
- Data, batches, declarations and options are opaque objects behind pointers that the caller frees.
  Besides handles, only a text, a hash, a timestamp, a file's stamp and plain counts are visible
  structs. They are pointers rather than handles because a host reads them value by value. C# frees
  data only when nothing refers to it.
- Testing: `cargo test` runs deterministic SQLite file and row corruption tests, storage-trait
  fault injection (failing on the Nth write to verify rollback), ABI, callback, panic and
  concurrency tests, and bounded `proptest` over call sequences and row edits. Coverage-guided
  `cargo-fuzz` targets over the C ABI decoders and entry points run on demand and in short CI
  smoke-runs. Custom SQLite VFS fault injection is skipped in v1.

Behaviour: [Damaged data](../guide/18-damaged-data.md),
[The C interface](../guide/21-c-interface.md).

---
status: accepted
---

# Storage sits behind an abstraction; SQLite is the first implementation

The core owns no database. Facts, current pointers and dependency bookkeeping are persisted through
a storage abstraction a host can implement; the first bundled implementation uses SQLite. The core
does no network I/O and never scans sources; a directory scanner is at most an optional companion
component. It touches files only to hash file content (ADR 0016), to keep and publish job files (ADR
0020) and to lock runs (ADR 0019).

## Considered Options

- **Embedded store in the core**: simplest to build, but forces one database on every host,
  including hosts that keep their facts in their own database.

## Consequences

- The abstraction's shape (what the engine reads and writes atomically on flush) is its own design
  question and must be expressible across the C ABI.
- In v1 the abstraction is simple batched row operations (current rows by key, rows by id, a
  search on columns, insert versions, set current), which custom storage implements and the
  engine composes, so staleness, orphaning and picks live only in the engine. Built-in SQLite also
  implements hard-coded specialized queries that push joins into SQL. Query trees that any
  storage could translate are a later idea (#32).

---
status: accepted
---

# Storage sits behind an abstraction; SQLite is the first implementation

The core owns no database. Facts, current pointers and dependency bookkeeping are persisted
through an internal storage abstraction; v1 ships one implementation, SQLite. A later version lets
a host supply its own. The core does no network I/O and never scans sources; a directory scanner
is at most an optional companion component. It touches files only to hash file content (ADR 0016),
to keep and publish job files (ADR 0020) and to lock runs (ADR 0019).

## Considered Options

- **Embedded store in the core**: simplest to build, but forces one database on every host,
  including hosts that keep their facts in their own database.
- **Custom storage across the C ABI in v1**: no planned app uses it, so nothing would test it, and
  it needs a second set of C functions that the host implements.

## Consequences

- In v1 the abstraction is a Rust interface that only the engine sees. What other ADRs say about
  custom storage applies once hosts can supply it.
- It consists of simple batched row operations (current rows by key, rows by id, a search on
  columns, insert versions, set current) that the engine composes, so staleness, orphaning and
  picks live only in the engine. They must stay expressible across a C ABI. Built-in SQLite also
  implements hard-coded specialized queries that push joins into SQL. Query trees that any storage
  could translate are a later idea (#32).

Behaviour: [Storage](../guide/19-storage.md).

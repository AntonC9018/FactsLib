---
status: accepted
---

# Built-in SQLite storage has a table per fact kind

The built-in SQLite storage generates one table per fact kind, with one row per fact version and
columns for each property's fingerprint and readable value (ADR 0011). A lookup is one index
search on its columns, a version is one row, and EF Core can map the tables and per-kind current
views directly (#30).

## Considered Options

- **One shared table with a row per property value**: no DDL when declarations change, but a
  version takes a row per property, a lookup on two properties joins the table with itself, and EF
  needs a pivoting view per kind that SQLite cannot index.

## Consequences

- The engine compares its saved declarations with the code's on open, for every host. A database
  without the engine's tables gets them then, since there is nothing to migrate (ADR 0032). Other
  changes to fact kinds are refused in v1 (#31).
- Tables and columns are numbered in the declared order, so after a change of order `Migrate`
  renames them and copies no facts. Each key property has its own column in the tables of facts and
  partitions.
- Each version has an integrity hash of its own row, which notices damage but not tampering. It
  labels a value with the property's position and leaves out missing ones, so adding a property at
  the end changes no hash. If a property's position changes, `Migrate` hashes the kind's
  versions again. It checks the old hash first and leaves a wrong one wrong, since a new one would
  hide the damage. Names are not in the hash, so only the saved declarations and the views have them.
- `Migrate` saves a changed rule declaration as the rule's next declaration version, so shared
  host code that changes many declarations needs no manual bumps. The host's implementation
  version covers only the rule's code.
- One counter numbers the versions of all kinds and the partitions. A fact's id is its first
  version's id. A pointer into a kind's table needs no kind when a declaration already names it.
- A job is a rule and an anchor id, so a rule whose anchor moves to another kind matches none of
  its old jobs. They are orphaned instead of passing to unrelated new jobs. A singleton uses its
  partition's id, so no table needs a special case.
- A removed rule orphans all its jobs, since outputs that nothing updates would look current.
  Their rows stay, so adding the rule back makes them current again.
- A derived kind's row names its job, or none for a manual entry. Jobs have no table.
- Every declaration version is kept, because an observation's columns are read by the declaration
  of its attempt. A set lookup takes a row per fact it found (ADR 0027).
- Indexes that search by values start with the partition, since the same key in two partitions is
  two facts. Indexes on ids do not. An index on just the partition keeps its facts in the order of
  their ids, so reading them page by page needs no sorting.
- A staleness check compares version ids inside its query. Only where they differ does it read the
  fingerprints of the new version and hash them, with a function of the engine that custom storage
  calls too. Most jobs have no new version, so hashing inside the query would save little.
- The engine calls SQLite only through a function table: by default its own bundled, hidden copy,
  or the host's when the host supplies one. The C# package loads the engine as an extension of the
  SQLite .NET already uses. A spike verified both modes in one binary
  (`research/host-supplied-sqlite`).
- The engine never takes part in a host's transaction, whose rollback would undo the engine's
  writes. Running host SQL inside a flush could be added later without changing anything else.
- The generated queries are meant to be read by people, in the views and in logs. They name their
  steps with `WITH`, after the declared kinds, instead of nesting them, so `Migrate` has to make the
  views again when a kind or a rule gets another name.
- A query that reads a whole partition works out each step once (`MATERIALIZED`), so its time grows
  with the number of facts, also when several rules make the same facts. One that reads a few facts
  works out the steps only for those, and so finds them by index.
- SQLite plans a statement once (`SQLITE_DBCONFIG_ENABLE_QPSG`). By default it plans a lookup again
  for each value it searches for, which took longer than the searches.
- Custom storage chooses its own layout.

Behaviour: [Storage](../guide/19-storage.md),
[Changing the declarations](../guide/17-changing-declarations.md).

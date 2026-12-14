---
status: proposed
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

- The engine saves its declarations in the database and compares them on open, for every host. An
  explicit `Migrate` call creates tables and columns for added fact kinds and properties; until
  the declarations match, every other call fails. Other changes are refused in v1 (#31).
- Each kind's table numbers its own versions; a fact's id is its first version's id. A pointer
  into a kind's table needs no kind when a declaration already names it.
- Attempts share one table across rules, since every attempt has the same columns. An attempt
  names its job by its rule and its anchor's fact id, which stays the same across the anchor's
  versions; a singleton's attempts have none.
- Observations share one table, with fixed columns for the fingerprints a lookup searched with:
  two in v1, more added when a declaration needs them. The saved declaration of the observing rule
  version says what each column holds, so declarations are kept for every rule version, until
  pruning removes them with their observations.
- Indexes that search by values, including lookups and the one current version per key, start
  with the partition, since the same key in two partitions is two facts. Indexes on ids do not.
- Custom storage chooses its own layout.

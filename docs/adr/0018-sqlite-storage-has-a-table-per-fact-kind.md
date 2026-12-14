---
status: proposed
---

# Built-in SQLite storage has a table per fact kind

The built-in SQLite storage generates one table per fact kind, with one row per fact version and
columns for each property's comparison value and readable value (ADR 0011). A lookup is one index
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
- Custom storage chooses its own layout.

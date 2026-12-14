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

- The engine creates tables and columns itself when fact kinds and properties are declared.
- Custom storage chooses its own layout.

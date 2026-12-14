---
status: proposed
---

# Scopes are sealed, opaque partitions, not a global filter

A scope, such as one year's thesis batch, is part of every fact's and job's identity: the same key
in two scopes names two facts. The host declares one scope key type with ordinary properties; the
engine stores its values but never interprets them, and storage interns each scope as an id that
leads the key of every row. Nothing in one scope depends on another.

## Considered Options

- **Host-declared scope properties applied as a global query filter** (EF Core `HasQueryFilter`):
  one concept instead of two, but identity would hang on a predicate the engine must add to every
  lookup, rescan and singleton, every fact kind would carry every scope property, and the filter is
  easy to bypass.
- **No scope, the year in every key**: every lookup must match the year by hand, and full rescans
  would need filters to avoid retracting other years.
- **A table or database per scope**: runtime DDL and per-scope migrations for no gain over a
  leading id column.

## Consequences

- Lookups, full rescans and singletons work within one scope; v1 has no dependencies across scopes.
- Declarations (fact kinds, rules, rule versions) are shared by all scopes.
- In v1 every call names exactly one scope. Scopes are created explicitly; opening one must find it
  unless the caller asks to create it if missing.
- Narrowing queries within a scope is a separate concept that never changes what a job sees.
- Dependencies across scopes, matching facts to the previous scope automatically, and frozen scopes
  are left for later.

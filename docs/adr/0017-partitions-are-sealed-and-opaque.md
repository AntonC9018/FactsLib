---
status: accepted
---

# Partitions are sealed and opaque, not a global filter

A partition, such as one year's thesis batch, is part of every fact's and job's identity: the same
key in two partitions names two facts. The host declares one partition key type with ordinary
properties. The engine stores its values but never interprets them, and storage interns each
partition as an id that leads the key of every row. Nothing in one partition depends on another.

## Considered Options

- **Host-declared partition properties applied as a global query filter** (EF Core
  `HasQueryFilter`): one concept instead of two, but identity would hang on a predicate the engine
  must add to every lookup, rescan and singleton. Every fact kind would carry every partition
  property, and the filter is easy to bypass.
- **No partition, the year in every key**: every lookup must match the year by hand, and full
  rescans would need filters to avoid retracting other years.
- **A table or database per partition**: runtime DDL and per-partition migrations for no gain over
  a leading id column.
- **Naming it scope or tenant**: "scope" reads as a narrowed region, which is what a closure is,
  and clashes with .NET DI scopes. "Tenant" promises access isolation between owners.

## Consequences

- Dependencies across partitions, matching facts to the previous partition automatically, and
  frozen partitions are left for later.

Behaviour: [Partitions](../guide/16-partitions.md).

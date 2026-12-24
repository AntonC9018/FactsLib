---
status: accepted
---

# Closures, filters and options narrow what a query returns

Hosts often want part of the work, such as everything one thesis affects. A query takes a closure:
starting fact keys and a direction, meaning everything reachable from them. It narrows only what
the query returns, never what a job reads or whether it is blocked.

## Considered Options

- **Judge blocking within the closure**: a job would run on inputs known to be out of date, because
  the stale job above it was left out.
- **Pass a host query instead of keys**: works only for SQLite. A later idea (#44).

## Consequences

- A closure follows anchors and the observations of latest attempts. Downstream, it also includes a
  stale job that would read a reachable fact now, since a job that never ran has no observations.
  What is still needed upstream of such a job is a separate question (#35).
- `QueryLineage` returns an upstream closure as one graph: the fact versions, the jobs and what
  each job read.
- The `Possible` blocking modes extend `Current` to unfinished jobs, unless they are stuck behind a
  failure (ADR 0009). A rule can require a mode for one lookup (ADR 0028).
- `QueryCurrent` filters cross the ABI as a small data tree. Lookups allow only "and" (ADR 0002), so
  their conditions cross it one by one, with the same checks of values. Each binding translates its own expressions and rejects what does
  not fit.
- Reports of manual entries and collisions narrow by fact kind and by the same filters. Only the key
  of a collision can be filtered, since its candidates may disagree about the rest.

Behaviour: [Running part of the work](../guide/13-running-part-of-the-work.md),
[Queries](../guide/11-queries.md).

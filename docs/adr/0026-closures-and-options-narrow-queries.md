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
- **Refuse a starting fact that does not exist**: the host would have to check each key first, and a
  fact can go away in between. Nothing is made from it, so nothing runs.
- **Blocking modes, each stricter than the one before**: they cannot wait for a job that lacks a
  fact without also waiting for a failed one. Each kind of job has a flag of its own instead.
- **Pass a host query instead of keys**: works only for SQLite. A later idea (#44).

## Consequences

- A closure follows anchors and the observations of latest attempts. Downstream, it also includes a
  stale job that would read a reachable fact now, since a job that never ran has no observations.
  What is still needed upstream of such a job is a separate question (#35).
- `QueryLineage` returns an upstream closure as one graph: the fact versions, the jobs and what
  each job read.
- By default, a job waits only for unfinished jobs behind the facts it would read now (ADR 0009).
  Flags add those that might lead to another fact: the ones that can still run, that failed, or that
  lack a fact. A lookup can ask for them too (ADR 0028).
- `QueryCurrent` filters cross the ABI as a small data tree. Lookups allow only "and" (ADR 0002), so
  their conditions cross it one by one, with the same checks of values. Each binding translates its
  own expressions and rejects what does not fit.
- Reports of manual entries and collisions narrow by fact kind and by the same filters. Only the key
  of a collision can be filtered, since its candidates may disagree about the rest.

Behaviour: [Running part of the work](../guide/13-running-part-of-the-work.md),
[Queries](../guide/11-queries.md).

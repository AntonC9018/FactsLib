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
- **Pass a host query instead of keys**: works only for SQLite; a later idea (#44).

## Consequences

- The host finds the starting keys with its own tools, such as EF Core for "everyone in group
  IA2201". The closure is evaluated again on every query, so it includes jobs that appeared since.
- A closure follows anchors and the observations of latest attempts. Downstream, it also includes a
  stale job that would read a reachable fact now, since a job that never ran has no observations.
  What is still needed upstream of such a job is a separate question (#35).
- One jobs query takes a closure and the wanted job states. `QueryLineage` returns an upstream
  closure as one graph: the fact versions, the jobs and what each job read.
- `BlockedJobs` is `Exclude` (default) or `Include`. `Include` also lets blocked jobs run, except
  those their own rule blocks (ADR 0028).
- `FailedJobs` is `ExcludeFailedInRun` (default), `ExcludeAllFailed` or `Include`. By default, jobs
  that failed in an earlier run are therefore tried again once per run.
- `BlockingMode` says which upstream jobs block: `Current` (default), those behind the facts the job
  would read now; `Possible`, also unfinished jobs that could lead to a fact a lookup would newly
  find, unless they are stuck behind a failure (ADR 0009); `PossibleWithFailed`, those too. A rule
  can require a mode for one lookup (ADR 0028).
- `ListCurrent` filters compare properties of one kind with constants, joined by "and" and "or".
  They cross the ABI as a small data tree that lookups share, though lookups allow only "and" (ADR
  0002). Each binding translates its own expressions and rejects what does not fit.
- Drift records and manual entries narrow by fact kind only. A full rescan takes no closure.

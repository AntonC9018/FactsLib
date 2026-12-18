---
status: accepted
---

# Staleness is derived from persisted state; flushing only persists

Execution uses two queues: jobs to run (the frontier) and pending updates (job results). A flush
writes pending updates to storage and computes nothing. Staleness is always derivable from persisted
state alone; any in-memory record of what changed is a disposable, rebuildable cache.

## Considered Options

- **A change log or dirty set as the source of truth**: cheaper queries, but wrong when storage
  changes outside the process, after a restart, or when a run crashes between flushes.

## Consequences

- Crash recovery recomputes the frontier from storage; unflushed results are redone.
- Storage must hold enough to compare what a fact was built from with what is current, without the
  host.
- A flush is all-or-nothing. In v1 it checks that each result's observations still match current
  state (a new version with an unchanged projection still matches); a stale result is kept as a
  historical version but not made current. A host-configurable check comes later.
- Only job results wait for a flush, at the end of their chunk (ADR 0019). A call that records input
  facts, rescans, or enters or withdraws a manual entry is a flush of its own, so the next query
  sees the change.
- A flush handles its results in kind-graph order, upstream rules first, so each result is
  checked against the outputs written earlier in the same flush.
- Each pass of execution is recorded as a run (start, end, status), so interrupted runs are
  reported on startup. Host side effects must be idempotent so a failed run can be redone.
- A frontier query decides whether a stale job is blocked by walking up from the facts it would read
  now, its anchor and whatever its lookups find, to the job whose version consumers get (none for a
  manual entry). Its observations would not do: a job that never ran has none, and a lookup may now
  find another fact. From an up-to-date upstream job the walk follows observations, which still
  match. Each upstream job is checked at most once per query, and jobs the queried ones do not
  depend on are never checked.
- With the `Possible` modes, a lookup that might newly find a fact has no version to walk up from,
  so the query asks once per searched kind about the jobs of every rule that leads to it, stopping
  at the first that blocks. Asking only its direct producers would miss a PDF that is not split yet,
  since its pages have no jobs. `PossibleWithFailed` looks for any stale job. `Possible` looks for
  one that could run now, neither failed nor blocked, so work stuck behind a failure does not count.
  Cheap checks run first (never run, attempt not accepted, old rule version); observations are
  re-checked only when those find nothing.
- A frontier query checks all jobs of its rule in one short read, counts them by state (ADR 0021)
  and keeps the ids of the stale ones in memory. WAL keeps no snapshot open across a run. Claiming
  a chunk checks its jobs again and drops those the query would no longer return. Jobs that become
  stale after the query wait for the next one.

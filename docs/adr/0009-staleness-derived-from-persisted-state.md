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

- Storage must hold enough to compare what a fact was built from with what is current, without the
  host.
- A flush is all-or-nothing. A host-configurable check of results comes later.
- A flush handles its results in kind-graph order, upstream rules first, so each result is
  checked against the outputs written earlier in the same flush.
- A blocking walk follows observations only above an up-to-date job, where they still match. Cheap
  checks run first (never run, attempt not accepted, old rule version); observations are
  re-checked only when those find nothing. Which jobs might add a fact is collected once for each
  kind, while the rules above are checked.
- A frontier query checks all jobs of its rule in one short read and keeps the ids of the stale ones
  in memory. WAL keeps no snapshot open across a run.

Behaviour: [Running](../guide/04-running.md), [Staleness](../guide/05-staleness.md),
[Running part of the work](../guide/13-running-part-of-the-work.md).

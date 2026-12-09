---
status: proposed
---

# The engine plans work; the host executes it

Invalidation and execution are separate. The engine detects which derived facts are stale and
yields a queue (or graph) of work to bring the system back to a fully resolved state; the host runs
the actual transformations (OCR, ZIP building, file generation) and commits their results back,
after which the engine continues propagation. Slow work never runs inside an engine-held
transaction.

## Considered Options

- **Engine calls host transformation callbacks and drives to a fixpoint itself** (Salsa-style
  demand-driven evaluation): simpler for hosts, but forces callbacks across the C ABI for slow,
  side-effecting work and couples the engine to the host's concurrency model.

## Consequences

- Committing a result needs optimistic concurrency: the host states which input versions it used,
  and the engine rejects or re-queues work whose observations no longer match (a projection it
  read changed, or a fact appeared or was retracted) meanwhile.
- v1 runs at most one job at a time per scope, which removes concurrent-commit conflicts from
  the first version.
- Every step the engine takes on the host's behalf (e.g. checking whether a job's inputs really
  changed) is also available as plain data, so helpers that "sync everything" are conveniences,
  never the only path.
- Whether the engine also offers an optional "drive to fixpoint" loop on top is left open; if it
  does, it must not marshal payloads across the boundary.

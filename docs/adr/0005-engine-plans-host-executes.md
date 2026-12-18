---
status: accepted
---

# The engine plans work; the host executes it

Invalidation and execution are separate. The engine finds stale derived facts and yields a queue
(or graph) of work that brings the system back to a resolved state; the host runs the
transformations (OCR, ZIP building, file generation) and commits the results, and the engine
continues propagation. Slow work never runs inside an engine-held transaction.

## Considered Options

- **Engine calls host transformation callbacks and drives to a fixpoint** (Salsa-style
  demand-driven evaluation): simpler for hosts, but needs callbacks across the C ABI for slow,
  side-effecting work and couples the engine to the host's concurrency model.

## Consequences

- Committing a result needs optimistic concurrency: the engine rejects or re-queues work whose
  observations, recorded when it resolved the job's inputs, no longer match (a projection it read
  changed, or a fact appeared or was retracted).
- v1 has at most one open chunk per partition (ADR 0019), so concurrent commits cannot conflict. The
  host may execute the jobs of that chunk in parallel.
- Every step the engine takes for the host (such as checking whether a job's inputs really
  changed) is also available as plain data, so "sync everything" helpers are conveniences, never
  the only path.
- The C# package offers such a helper, `ExecuteAll` (ADR 0021). It runs on the host's side of the
  boundary, so the Rust core still never calls host code to execute jobs.

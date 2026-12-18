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

- Committing a result needs optimistic concurrency, since the inputs may change while the host
  works.
- v1 has at most one open chunk per partition (ADR 0019), so concurrent commits cannot conflict.
- Every step the engine takes for the host is also available as plain data, so "sync everything"
  helpers are conveniences, never the only path. The C# helper `ExecuteAll` (ADR 0021) runs on the
  host's side of the boundary, so the Rust core never calls host code to execute jobs.

Behaviour: [Running](../guide/04-running.md),
[Running part of the work](../guide/13-running-part-of-the-work.md).

---
status: accepted
---

# Staleness is decided by observed inputs, not timestamps or dirty flags

A job is stale only when the content of inputs it *actually read* changed, not when something
upstream was touched. Each dependency declares what matters in the upstream fact (a projection of
its properties, all of them, or only its existence), compared by durable content hashes plus rule
versions. This gives early cutoff: propagation stops when a re-run produces an identical result or
the changed property is not one the consumer reads.

## Considered Options

- **Per-document dirty flags**: failed in `thesis_automation`, since staleness is per job, not per
  document, and caused false propagation.
- **Modification timestamps**: metadata, not versions; unstable across copies, retries and manual
  entries.
- **Provider comparison with silent rebinding** (`thesis_automation` Model A): rewrites what a job
  read whenever an equal version arrives, costing a write per consumer and destroying the evidence
  when a declaration misses a property the job uses.
- **Throw when a job reads a property outside its projection**: reading is harmless, such as for a
  log. Only an output that depends on the property is a mistake.

## Consequences

- A check runs the lookups again in their order and compares what each finds with its observation. A
  property that a later lookup searches with joins the projection of the dependency it came from.
  The values searched for are saved only for reports.
- The engine cannot tell when an output depends on a property outside the projection. Such an output
  goes out of date unnoticed, so the declaration is the host's responsibility.

Behaviour: [Staleness](../guide/05-staleness.md), [Lookups](../guide/06-lookups.md).

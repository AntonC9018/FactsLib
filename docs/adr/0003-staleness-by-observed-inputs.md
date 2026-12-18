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

## Consequences

- Staleness has at least three values: up to date, potentially affected (downstream of a stale
  job, computed on request, never stored), and stale (verified to differ).
- Absence is an input too. A lookup's observation records the searched values and the outcome
  (nothing, the fact found or picked, or several). It is stale exactly when the lookup would now
  give a different outcome: a changed projection, an appearance, a retraction or a different pick.
  "Several" keeps no versions: more or other matches would fail the same way, so only finding one
  or none ends it; the matched keys go in the attempt's error. A set lookup records every fact it
  found instead (ADR 0027).
- A property a later lookup searches with joins the projection of the dependency it came from, so
  a changed search value already makes that dependency stale. Each observation is then checked on
  its own with its stored search values, never by re-running a chain in order.
- A version with an equal projection never rewrites observations; only pruning rebinds them (ADR
  0007).
- A rule has an implementation version the host increments when its code changes, and a
  declaration version the engine increments when its declaration changes (ADR 0018), except for its
  blocking conditions (ADR 0028); a change to either makes its jobs stale even with unchanged
  inputs.
- A job is also stale, whatever its inputs, when its latest attempt has no accepted result (ADR
  0015), a user asked for a rerun (ADR 0022), one of its rows is unreadable (ADR 0024) or it ran
  with a gap its rule now forbids (ADR 0028).
- A failed attempt is recorded with its run and observations like a successful one, so it goes
  stale by the same comparison: only a changed projection, an appearance, a retraction, a new rule
  version (either one) or a rerun request ends the failed state.

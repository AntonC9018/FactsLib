---
status: accepted
---

# Staleness is decided by observed inputs, not timestamps or dirty flags

A job is stale only when the inputs it *actually read* changed in content, not when an upstream
thing was touched. Each dependency declares which part of the upstream fact matters (a projection
of its properties, all of its properties, or only whether it exists), and comparison is by durable
content hashes plus rule versions. This gives early cutoff: if a re-run produces an identical
result, or a changed upstream property is not one the consumer reads, propagation stops.

## Considered Options

- **Per-document dirty flags**: broke down in `thesis_automation` because staleness is per
  job, not per document, and caused false propagation.
- **Modification timestamps**: metadata, not versions; unstable across copies, retries and
  overrides.
- **Provider comparison with silent rebinding** (`thesis_automation` Model A): rewrites what a job
  read whenever an equal version arrives, costing a write per consumer and destroying the evidence
  when a declaration misses a property the job uses.

## Consequences

- Staleness is at least three-valued: up to date, potentially affected (downstream of a stale
  job, computed when asked and never stored), and stale (verified to differ).
- Absence is an input too. A lookup's observation records the values it searched and its outcome
  (nothing, the fact found or picked, or several, with their keys), and is stale exactly when
  running the lookup again now gives a different outcome: a changed projection, an appearance, a
  retraction or a different pick.
- Observations are never rewritten when a version with an equal projection arrives; only pruning
  rebinds them (ADR 0007).
- A rule's version is a small number the host increments; any change makes its jobs stale even
  when inputs are unchanged.
- A failed attempt is recorded with its run and its observations, like a successful one, so a
  recorded failure goes stale by the same comparison: only a changed projection, an appearance, a
  retraction or a new rule version ends the failed state.

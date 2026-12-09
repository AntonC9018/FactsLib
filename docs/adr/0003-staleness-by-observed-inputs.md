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

## Consequences

- Staleness is at least three-valued: up to date, potentially affected (an input changed upstream,
  not yet verified), and stale (verified to differ).
- Absence is an input too: an observation of "nothing found" must be recorded so that the later
  arrival of a matching fact makes the consuming job stale.
- Bumping a rule's version must make its jobs stale even when inputs are unchanged.
- A failed attempt is recorded with its run and its observations, like a successful one, so a
  recorded failure goes stale by the same comparison: only a changed projection, an appearance, a retraction or a new
  rule version ends the failed state.

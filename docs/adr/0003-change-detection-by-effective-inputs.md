---
status: accepted
---

# Staleness is decided by effective inputs, not timestamps or dirty flags

A derived fact is stale only when the inputs it *actually used* changed in content, not when an
upstream thing was touched. Each dependency declares which part of the upstream fact matters (all
of it, a projection of fields, or "always"), and comparison is by durable content hashes plus rule
versions. This gives early cutoff: if a re-run produces an identical result, or a changed upstream
field is not one the consumer reads, propagation stops.

## Considered Options

- **Per-document dirty flags**: broke down in `thesis_automation` because staleness is per
  derivation, not per document, and caused false propagation.
- **Modification timestamps**: metadata, not versions; unstable across copies, retries and
  overrides.

## Consequences

- Staleness is at least three-valued: clean, possibly-affected (an input changed upstream, not yet
  verified), and stale (verified to differ).
- Absence is an input too: a dependency that resolved to "nothing" must be recorded so that the
  later arrival of a matching fact invalidates the consumer.
- Bumping a rule's version must invalidate its outputs even when inputs are unchanged.

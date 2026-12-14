---
status: proposed
---

# Immutable fact versions with explicit current pointers

Every fact version is immutable and has its own identity; its fact kind and key name the fact it
belongs to. The current version is an explicit pointer per fact, not "latest by creation time".
Jobs record the exact versions they read as observations.

## Considered Options

- **Mutable rows updated in place**: loses provenance, so "what was this built from" and
  optimistic concurrency become impossible.
- **`ORDER BY CreatedAt DESC`**: breaks under manual overrides, failed runs, retries, staged results
  and parallel execution.

## Consequences

- Only current versions are invalidated; history stays untouched.
- Supersession is defined by matching fact kind and key, not by comparing dependency lists.
- Pruning removes an old version only when a newer one has an equal projection for every
  observation pointing at it, and rebinds those observations to it; other versions are kept.
- Recording values equal to the current version's still writes a new version, keeping the history
  of every recording and leaving room for a dependency on any new version (ADR 0011). Nothing goes
  stale, and v1 does not prune.

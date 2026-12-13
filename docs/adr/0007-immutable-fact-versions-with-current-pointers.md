---
status: proposed
---

# Immutable fact versions with explicit current pointers

Every fact version is immutable and has its own identity; the fact's kind and key identify which
fact it is a version of. Which version is current is an explicit pointer per fact, not
"latest by creation time". Jobs record the exact versions they read as observations.

## Considered Options

- **Mutable rows updated in place**: loses provenance and makes "what was this built from" and
  optimistic concurrency impossible.
- **`ORDER BY CreatedAt DESC`**: breaks under manual overrides, failed runs, retries, staged results
  and parallel execution.

## Consequences

- Only current versions are ever invalidated; history stays untouched.
- Supersession is defined by matching fact kind and key, not by comparing dependency lists.
- Pruning removes an old version only when a newer version has an equal projection for every
  observation that points at it, and rebinds those observations to it; other versions are kept.

---
status: accepted
---

# Immutable fact versions with explicit current pointers

Every fact version is immutable, apart from a file's remembered modification time (ADR 0016), and
has its own identity; its fact kind and key name the fact it belongs to. Explicit marks say which
versions are current, one per job that outputs the fact and one for a manual entry, and the version
consumers get is picked from those on read (ADR 0025). It is never "latest by creation time". Jobs
record the exact versions they read as observations.

## Considered Options

- **Mutable rows updated in place**: loses provenance, so "what was this built from" and
  optimistic concurrency become impossible.
- **`ORDER BY CreatedAt DESC`**: breaks under manual entries, failed runs, retries, staged results
  and parallel execution.

## Consequences

- Supersession is defined by matching fact kind, key and job, not by comparing dependency lists.
- An accepted result writes new versions even when their values equal the current ones, so each
  version names the attempt that wrote it and no extra rows link attempts to versions. Nothing
  downstream goes stale.
- Pruning is not in v1. It would remove an old version only when a newer one has an equal
  projection for every observation pointing at it, and would rebind those observations to it.

Behaviour: [Facts](../guide/02-facts.md), [Storage](../guide/19-storage.md).

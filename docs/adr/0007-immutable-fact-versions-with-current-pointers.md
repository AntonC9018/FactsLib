---
status: proposed
---

# Immutable fact versions with explicit current pointers

Every fact version is immutable and has its own identity; a separate logical key identifies the
slot it versions. Which version is current is an explicit pointer per logical key, not
"latest by creation time". Derived facts record the exact versions they were built from.

## Considered Options

- **Mutable rows updated in place**: loses provenance and makes "what was this built from" and
  optimistic concurrency impossible.
- **`ORDER BY CreatedAt DESC`**: breaks under manual overrides, failed runs, retries, staged results
  and parallel execution.

## Consequences

- Only current versions are ever invalidated; history stays untouched.
- Supersession is defined by matching kind and logical key, not by comparing dependency lists.

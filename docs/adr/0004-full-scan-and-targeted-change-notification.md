---
status: accepted
---

# Both full rescans and targeted change notifications are first-class

The host may either tell the engine exactly what changed (a file was dropped, a setting was edited)
or ask it to rescan everything and discover changes itself. Both paths must converge on the same
result; targeted notification is an optimisation, never a different semantics.

## Consequences

- External sources (files, settings) need a cheap identity-plus-content-hash form so a rescan can
  diff against recorded state.
- A full rescan doubles as a consistency check and as crash recovery after a missed notification.

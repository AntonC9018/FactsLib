---
status: accepted
---

# Both full rescans and targeted change notifications are first-class

The host may either tell the engine exactly what changed (a file was dropped, a setting was edited)
or ask it to rescan everything and discover changes itself. Both paths must converge on the same
result; targeted notification is an optimisation, never a different semantics.

## Consequences

- External sources (files, settings) are recorded as a key plus properties, whose content is
  hashed by the engine or stood in for by a cheap host-chosen stamp (ADR 0011), so a rescan can
  diff against recorded state.
- A full rescan doubles as a consistency check and as crash recovery after a missed notification.
- A full rescan is complete for one input fact kind in one scope: keys it does not report are
  retracted. Rescans of a narrower subset (a directory, a filter) are left for later.

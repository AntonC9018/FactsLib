---
status: accepted
---

# Both full rescans and targeted change notifications are first-class

The host either tells the engine exactly what changed (a file dropped, a setting edited) or asks it
to rescan everything and find the changes. Both paths must reach the same result; targeted
notification is an optimisation, never different semantics.

## Consequences

- External sources (files, settings) are recorded as a key plus properties whose content the
  engine hashes (ADR 0011); files use the file content type (ADR 0016), so a rescan can diff
  against recorded state.
- A full rescan doubles as a consistency check and as crash recovery after a missed notification.
- A full rescan covers one input fact kind in one partition; keys it omits are retracted. Narrower
  rescans come later.

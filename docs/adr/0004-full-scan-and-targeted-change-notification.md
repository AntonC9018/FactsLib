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
- The host reads the source, such as a folder or a workbook, and passes every key with its values;
  the engine only compares them with the recorded facts. When the source could not be read
  completely, the host records the facts it did read instead, since a full rescan would retract the
  rest.
- A source without stable keys, such as rows of a workbook, is matched by the host before the
  rescan: it lists the current facts and decides which row continues which fact. What counts as the
  same thing is a business rule (ADR 0002).

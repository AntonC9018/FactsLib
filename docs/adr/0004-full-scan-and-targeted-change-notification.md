---
status: accepted
---

# Both full rescans and targeted change notifications are first-class

The host either tells the engine exactly what changed (a file dropped, a setting edited) or asks it
to rescan everything and find the changes. Both paths must reach the same result; targeted
notification is an optimisation, never different semantics. The host reads the source and passes
every key with its values, and the engine only compares them with the recorded facts, so a rescan
also serves as a consistency check and as crash recovery.

## Consequences

- A full rescan covers one input fact kind in one partition. Narrower rescans come later.
- A source without stable keys is matched by the host before the rescan. What counts as the same
  thing is a business rule (ADR 0002).

Behaviour: [Facts](../guide/02-facts.md).

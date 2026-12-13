---
status: proposed
---

# Derived facts can be manually overridden

A user can replace a derived fact mid-graph (correct an extraction, substitute a generated file)
even though its dependencies would produce something else. The override is a first-class version of
that fact: consumers depend on it as on a computed one, and the engine does not silently overwrite
it when upstream inputs change.

## Consequences

- What happens to an override when its upstream inputs change (keep, flag for review, drop) is an
  explicit policy, not an accident of recomputation order.
- Generic audit metadata (who, when, which run created a version) stays separate from the domain's
  notion of where a value came from, to avoid contradictory states.
- An override may be a retraction ("this page is junk"), the only way a user retracts a derived
  fact.
- Retracting or orphaning the overridden fact discards the override: it stays in history, a drift
  record reports it, and it is not reinstated.

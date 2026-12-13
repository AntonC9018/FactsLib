---
status: proposed
---

# Derived facts can be manually overridden

A user can step into the middle of the graph and replace a derived fact (e.g. correct an
extraction, or substitute a generated file) even though its dependencies would produce a different
output. The override is a first-class version of that fact: downstream consumers depend on it
exactly as they would on a computed one, and the engine does not silently overwrite it when
upstream inputs change.

## Consequences

- What happens to an override when its upstream inputs later change (keep, flag for review, drop)
  is an explicit policy, not an accident of recomputation order.
- Generic audit metadata (who/when/which run created a version) is kept separate from the domain's
  own notion of where a value came from, to avoid contradictory states.
- An override may be a retraction ("this page is junk"); it is the only way a user retracts a
  derived fact.
- When the fact an override replaces is retracted or orphaned, the retraction wins: the override
  stays in history, a drift record reports it was discarded, and it is not reinstated if the fact
  reappears.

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
- The job that produced an overridden fact leaves the frontier, so a rerun cannot overwrite the
  override or its file. Jobs above it run as usual; when their changes reach the overridden job's
  inputs, a drift record reports it. In v1, one overridden output keeps a multi-output job out.
- An override of a file keeps its own copy of it (ADR 0020).
- Dropping an override is how a rerun wins: the job is stale again and its new result is current.
- Orphaning hides an override like any output of the orphaned job: it is current again if the
  anchor reappears, and a drift record, computed on query, reports it meanwhile. Nothing is
  discarded at write time, so no change has to spread downstream.
- A job result that arrives while any of its outputs has an active override (the job started
  before the override) is rejected as a whole, like a stale result (ADR 0009): every output is
  kept as history and none is made current, as if the job had never run. So an active override is
  always its fact's current version, and every version an accepted attempt made became current.
- Storage keeps a small table of active overrides (fact kind, fact, and the rule and anchor of the
  job it silences), so the frontier skips those jobs with one indexed check. A row is removed when
  its override is dropped.

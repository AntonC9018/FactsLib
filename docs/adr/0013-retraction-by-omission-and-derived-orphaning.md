---
status: proposed
---

# Jobs own their outputs; orphaned outputs are not current by derivation

A job's result replaces its whole output set: outputs that the previous result had and the new one
omits (pages 9 and 10 after re-splitting a PDF from 10 to 8 pages) are retracted in the same flush.
A retraction is stored as a fact version without content. Outputs of an orphaned job get no
retraction: a derived fact is current only while its anchor chain is current, which the engine
checks with one fixed join per fact kind, generated from the declared kind graph.

## Considered Options

- **Host retracts derived facts explicitly**: rule code would have to remember what it produced, the
  "host lists keys" problem ADR 0012 rejects.
- **Cascade retractions inside the flush**: a flush would compute and write transitively, against
  ADR 0009.
- **Retire orphaned jobs step by step**: retractions written level by level, one flush round per
  level, with consumers blocked meanwhile; too slow without in-memory views.
- **Derive omission too**: no retraction rows for derived facts at all, but omitted outputs would
  leave no trace in their own history.

## Consequences

- Every read of current facts (lookups, the frontier, listing, observation checks) goes through the
  generated join; a path that reads the pointer alone leaks dead facts.
- Retracting an input writes one row, and consumers see its whole subtree gone at once.
- If the anchor reappears and its job is up to date (early cutoff), the old outputs are current
  again without re-running.
- A failed attempt retracts nothing; the previous outputs stay current.
- Host reactions to retraction (deleting files) are not in v1. A materialized, engine-internal
  record of retired outputs is a possible later optimisation, not a v1 feature.
- Storing a retraction as a version is the least settled part; revisit it if it complicates
  storage.

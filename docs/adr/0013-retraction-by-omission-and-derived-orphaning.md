---
status: accepted
---

# Jobs own their outputs; orphaned outputs are not current by derivation

A job's result replaces its output set: outputs it omits (pages 9 and 10 after a PDF shrinks from
10 to 8 pages) are retracted in the same flush, for that job only (ADR 0025). A retraction is a
fact version without content. Outputs of an orphaned job get no retraction: a derived fact only
counts as current while the fact it was made from (its job's anchor) is still current, and so on
up the chain. The engine checks this on every read instead of marking rows when something is
retracted.

## Considered Options

- **Host retracts derived facts**: rule code must track what it produced, which ADR 0012 rejects.
- **Cascade inside the flush**: the flush would compute, against ADR 0009.
- **Retire orphans level by level**: one flush round per level, consumers blocked meanwhile; too
  slow without in-memory views.
- **Derive omission too**: omitted outputs would leave no trace in their history.

## Consequences

- Every read of current facts (lookups, anchor listing, `QueryCurrent`, EF) goes through a view per
  derived kind that `Migrate` generates. It joins up the anchor chain with a fixed maximum depth
  taken from the kind graph, and picks one version per fact (ADR 0025).
- Host reactions to retired outputs are not in v1. An engine-internal record of them is a possible
  later optimisation.
- Retraction as a version is the least settled part; revisit it if it complicates storage.

Behaviour: [Removal](../guide/08-removal.md), [Storage](../guide/19-storage.md).

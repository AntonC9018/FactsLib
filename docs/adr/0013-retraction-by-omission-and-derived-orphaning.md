---
status: proposed
---

# Jobs own their outputs; orphaned outputs are not current by derivation

A job's result replaces its output set: outputs it omits (pages 9 and 10 after a PDF shrinks from 10
to 8 pages) are retracted in the same flush. A retraction is a fact version without content.
Outputs of an orphaned job get no retraction: a derived fact is current only while its anchor chain
is, checked by one join per fact kind generated from the kind graph.

## Considered Options

- **Host retracts derived facts**: rule code must track what it produced, which ADR 0012 rejects.
- **Cascade inside the flush**: the flush would compute, against ADR 0009.
- **Retire orphans level by level**: one flush round per level, consumers blocked meanwhile; too
  slow without in-memory views.
- **Derive omission too**: omitted outputs would leave no trace in their history.

## Consequences

- Every read of current facts goes through the generated join; reading the pointer alone leaks
  dead facts.
- Retracting an input writes one row and hides its whole subtree.
- An anchor that reappears with its job up to date makes the old outputs current again.
- Failures retract nothing.
- Host reactions (deleting files) are not in v1; an engine-internal record of retired outputs is a
  possible later optimisation.
- Retraction as a version is the least settled part; revisit it if it complicates storage.

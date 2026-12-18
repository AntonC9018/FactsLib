---
status: accepted
---

# Business rules stay in host code; the engine is domain-agnostic

The engine records facts and their dependencies, and tells the host what is stale. It never runs
domain logic: selectors, completeness criteria and transformations live in host code. Lookups only
test equality between a fact kind's properties and constants or properties the job already read,
as the rule declares; a set lookup reads every match (ADR 0027). The engine resolves them, records
what each job observed (which fact versions, found by which lookups), and reasons only over those
observations, hashing the declared properties itself (ADR 0011).

## Considered Options

- **Rules in the database or query language** (such as C# lambdas translated to SQL): tried in
  `thesis_automation` and unsustainable; helper functions and code-backed lookups do not translate.
- **Engine-side rule DSL**: in practice language-specific, and duplicates the host's type system.

## Consequences

- A rule may declare that a job is blocked while a lookup finds nothing or leaves a fact unmatched
  (ADR 0028). The engine checks only that; any other idea of "complete" is host code.
- Finding and verifying candidates after a change uses persisted observations and their hashes
  (plain joins and equality), never callbacks into host code other than the pure host functions
  of computed properties (ADR 0023).
- Lookup declarations are parsed once from restricted host expressions (equalities joined by
  "and"); a value calculated by host code is a computed property (ADR 0023).

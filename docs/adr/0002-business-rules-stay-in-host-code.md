---
status: accepted
---

# Business rules stay in host code; the engine is domain-agnostic

The engine records facts and the dependencies between them, and tells the host what has become
stale. It never evaluates domain logic: selectors, completeness criteria and transformations live
in host code. Lookups only test equality between a fact kind's properties and constants or
properties of facts the job already read, as the rule declares them; the engine resolves them,
records what each job observed (which fact versions, found by which lookups), and reasons only over
those recorded observations, hashing the declared properties itself (ADR 0011).

## Considered Options

- **Rules expressed in the database / query language** (e.g. translating C# lambdas to SQL): tried
  in `thesis_automation` and proved unsustainable; helper functions and code-backed lookups do not
  translate.
- **Engine-side rule DSL**: would make the engine language-specific in practice and duplicate the
  host's type system.

## Consequences

- Candidate discovery and verification after a change work from persisted observations and their
  hashes (plain joins and equality), never by calling back into host code.
- Lookup declarations are parsed once from restricted host expressions (equality joined by "and");
  matching on values computed by host functions is open in #24.

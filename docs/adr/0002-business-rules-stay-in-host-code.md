---
status: accepted
---

# Business rules stay in host code; the engine is domain-agnostic

The engine records facts and the dependencies between them, and tells the host what has become
stale. It never evaluates domain logic: selectors, matching, completeness criteria and
transformations live in host code. The host reports to the engine *what each job observed*
(which fact versions, found by which lookups, with which projected content), and the engine reasons
only over those recorded observations.

## Considered Options

- **Rules expressed in the database / query language** (e.g. translating C# lambdas to SQL): tried
  in `thesis_automation` and proved unsustainable; helper functions and code-backed lookups do not
  translate.
- **Engine-side rule DSL**: would make the engine language-specific in practice and duplicate the
  host's type system.

## Consequences

- Candidate discovery after a change must work from persisted observations (plain joins/lookups),
  with exact re-verification delegated back to host code where needed.

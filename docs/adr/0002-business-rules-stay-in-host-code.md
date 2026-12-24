---
status: accepted
---

# Business rules stay in host code; the engine is domain-agnostic

The engine records facts and their dependencies, and tells the host what is stale. It never runs
domain logic: selectors, completeness criteria and transformations live in host code. Lookups only
test whether a fact kind's properties equal, or differ from, constants or properties the job already
read (ADR 0027). Null equals null, as in the host languages. The engine resolves them, records what each job observed, and reasons only over those
observations, hashing the declared properties itself (ADR 0011).

## Considered Options

- **Rules in the database or query language** (such as C# lambdas translated to SQL): tried in
  `thesis_automation` and unsustainable, since helper functions and code-backed lookups do not
  translate.
- **Engine-side rule DSL**: in practice language-specific, and duplicates the host's type system.

- **A missing value matches nothing**, as in SQL: a condition would mean something else than the same
  expression in the host's code, and there would be no way to ask for missing values with `==`.

## Consequences

- Finding and verifying candidates after a change uses persisted observations and their hashes
  (plain joins and comparisons). It never calls host code, except the pure host functions of computed
  properties (ADR 0023).

Behaviour: [Lookups](../guide/06-lookups.md),
[Set lookups and blocking conditions](../guide/07-set-lookups.md).

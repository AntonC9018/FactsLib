---
status: accepted
---

# Computed properties call host functions on read

A lookup may match on a value calculated from a fact's properties, such as a page assignment's slot
from its document type and language. A fact kind declares such a computed property as one call of a
host function on properties it lists, and storage calls that function whenever a query reads the
value. Nothing is stored, so editing the function needs no recalculation and makes stale exactly
the jobs whose answer changed.

## Considered Options

- **A job outputs the value as an ordinary property**: always possible, but a value on an expensive
  output, such as an OCR extraction, reruns OCR whenever the function changes.
- **Translate the function into an engine expression language evaluated in SQL**: a second language
  kept in step with C#, and C# expression trees cannot hold `switch`.
- **Compute on write and store the value**: every function change needs a version and a
  recalculation of existing facts, and forgetting the version silently breaks searches.

## Consequences

- Built-in SQLite registers each host function on every connection it opens. Custom storage says
  whether it supports host functions. If it does not, declaring a computed property fails at
  startup. Storage where each call is a round trip comes after v1.
- Answering what is stale needs the host's functions registered, so ADR 0002's "never callbacks into
  host code" now excludes host functions only.
- C# declares the call and its inputs explicitly, such as
  `kind.Computed("Slot", x => MapDocumentSlot(x.Type, x.Language), version: 1)`. A property of the
  class may carry the value too, and the engine never calls its getter. Extension properties cannot
  appear in expression trees (CS9296, checked on .NET 10 and 11 RC1).
- A computed property has an implementation version the host raises when the function's body
  changes, and a declaration version that `Migrate` raises (ADR 0018).

Behaviour: [Computed properties](../guide/15-computed-properties.md).

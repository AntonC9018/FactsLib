---
status: proposed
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
  whether it supports host functions; if it does not, declaring a computed property fails at
  startup. Storage where each call is a round trip comes after v1.
- Answering what is stale needs the host's functions registered, so ADR 0002's "never callbacks into
  host code" now excludes host functions only.
- The host function must be pure; the engine cannot check this. A throw fails the query with an
  error naming the fact and the function. Returning null means no value, which matches nothing.
- Inputs are the fact's own properties. A property kept only as a hash is passed as a hash
  (C# `Hash<T>`).
- A computed property can be used wherever a property is read (both sides of a lookup, projections,
  picks, `ListCurrent` filters), but never in a key.
- C# declares the call and its inputs explicitly, for a record property or a shadow name read in
  lookups with `Facts.Property<T>(fact, "Name")`:
  `kind.Computed<Slot?>("Slot", x => MapDocumentSlot(x.Type, x.Language))`. The engine never calls
  the record's getter. Extension properties cannot appear in expression trees (CS9296, checked on
  .NET 10 and 11 RC1).
- Like a rule, a computed property has an implementation version the host raises when the
  function's body changes, and a declaration version `Migrate` raises when the declaration changes.
  Adding, changing and removing computed properties are allowed. A raised version makes nothing
  stale by itself; it names the cause in the staleness reason.
- No indexes on computed properties in v1, so a search on one checks the rows that its other,
  indexed properties leave.

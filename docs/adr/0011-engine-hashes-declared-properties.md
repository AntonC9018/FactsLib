---
status: proposed
---

# The engine hashes declared properties

Each fact kind declares typed properties (integer, string, bytes, bool), and the host passes a
fact version's property values to the engine, which hashes each one with BLAKE3-256 (type and
property mixed in) and derives a projection's hash from its properties' hashes. Observations keep
the projection hash they saw, so staleness is one fixed-size equality test, and the engine never
needs old values to decide staleness. Values are also stored readable by default, for matching
lookups and for debugging; a property can opt out (large or private content), and content passed
through the streaming hasher is never stored.

## Considered Options

- **Store observed values**: a 5 MB scan copied per consumer, old payloads pinned by history, and
  no compact index for the frontier query.
- **Host computes projection hashes**: whoever records a fact would have to know every consumer's
  projection, every binding would re-implement canonical hashing, and the engine could not check it.
- **Non-cryptographic hash (xxh3)**: faster, but reading files dominates either way, and BLAKE3
  also resists deliberately crafted collisions at no measurable cost.

## Consequences

- A collision can only hide a change (a missed recompute), never cause a recompute; at 256 bits it
  is negligible. Non-canonical encoding by the host is the realistic risk, and causes needless
  recomputes, not loops.
- Per-property hashes are kept for each version, so a projection declared later is computed
  without the host re-recording facts.
- Large content reaches the engine either through a streaming hasher in the ABI or as a
  host-chosen stand-in (such as size and modification time) in an ordinary property.
- No floating-point properties in v1; hosts encode such values as strings or bytes.
- There is no "rerun on any new version" dependency: outputs refer to other facts by key, never
  by version id, so a re-record with identical values changes nothing a consumer read. If a real
  case appears, it is cheap to add as a dependency whose observed hash is the version id.
- In v1 the engine displays bytes properties as hex. Host-registered formatters (with some host
  context) are left for later.

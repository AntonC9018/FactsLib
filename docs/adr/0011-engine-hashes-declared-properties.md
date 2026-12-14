---
status: proposed
---

# The engine hashes declared properties

Each fact kind declares typed properties (integer, string, bytes, bool, and file content from ADR
0016). The host passes a fact version's property values to the engine, which keeps one comparison
value per property: the value's bytes when shorter than 32 bytes, otherwise their BLAKE3-256 hash.
A property declared private is always hashed. The comparison value depends on the value alone, not
on its type or property, so equal values compare equal across fact kinds; the projection's hash
mixes in each property's identity with its comparison value. Observations keep the projection hash
they saw, so staleness is one fixed-size equality test and never needs old values. Long values are
also stored readable by default, for debugging; a property can opt out (large content), and content
passed through the streaming hasher is never stored.

## Considered Options

- **Store observed values**: a 5 MB scan copied per consumer, old payloads pinned by history, and
  no compact index for the frontier query.
- **Host computes projection hashes**: whoever records a fact must know every consumer's
  projection, every binding re-implements canonical hashing, and the engine cannot check it.
- **Type and property mixed into every value's hash**: "Ivanov" would hash differently in an
  extraction and an assignment, so lookups could not compare stored hashes and a binding could not
  compute a property's hash from the value alone.
- **Hash every value, however short**: a 6-byte name would take a 32-byte hash and a second,
  readable copy.
- **Non-cryptographic hash (xxh3)**: faster, but reading files dominates either way, and BLAKE3
  also resists crafted collisions at no measurable cost.

## Consequences

- A collision can only hide a change (a missed recompute), never cause one, and is negligible at
  256 bits. The realistic risk is non-canonical encoding by the host, which causes needless
  recomputes, not loops.
- Lookups compare only properties of the same type that are both private or both not; the rest
  are rejected at declaration, since a private "Ivanov" is a hash and a public one its bytes.
  Bindings show the choice in the type (C# `Hash<T>` for private properties).
- Comparison values are kept for each version, so a projection declared later needs no
  re-recording.
- Large content reaches the engine through a streaming hasher in the ABI or a file content
  property (ADR 0016).
- No floating-point properties in v1; hosts encode them as strings or bytes.
- No "rerun on any new version" dependency: outputs refer to facts by key, never by version id, so
  re-recording identical values changes nothing a consumer read. If a real case appears, add a
  dependency whose observed hash is the version id.
- In v1 the engine shows bytes properties as hex; host-registered formatters (with host context)
  come later.

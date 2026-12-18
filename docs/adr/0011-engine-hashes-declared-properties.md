---
status: accepted
---

# The engine hashes declared properties

Each fact kind declares typed properties (integer, timestamp, string, bytes, bool, and file content
from ADR 0016). The host passes a fact version's property values to the engine, which keeps one
fingerprint per property: the value's bytes when shorter than 32 bytes, otherwise their
BLAKE3-256 hash. A private property is always hashed. The fingerprint depends on the value alone,
not on its type or property, so equal values compare equal across fact kinds; the projection's hash
mixes in each property's identity with its fingerprint. Observations keep the projection hash
they saw, so staleness is one fixed-size equality test and never needs old values. Long values are
also stored readable by default, since jobs read their inputs from the engine. A property can opt
out (large content), and content passed through the streaming hasher is never stored; jobs then get
only its fingerprint.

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
- Strings are stored and compared exactly as given, byte by byte. Text that looks equal but is
  encoded differently, such as "ț" as one character or as two, does not match; the host brings text
  to one form before recording it. Unicode normalization in the engine would return other text than
  was saved, could break file paths, and would still miss look-alikes such as "ţ" and "ț".
- Lookups compare only properties of the same type that are both private or both not; the rest
  are rejected at declaration, since a private "Ivanov" is a hash and a public one its bytes.
  Bindings show the choice in the type (C# `Hash<T>` for private properties).
- Fingerprints are kept for each version, so a projection declared later needs no
  re-recording.
- A value may be missing, which differs from empty text. Key properties cannot be. A missing value
  matches nothing in a lookup, and a lookup that searches with one finds nothing. It adds nothing to
  a projection's hash, so adding a property to a fact kind leaves the jobs that depend on the whole
  fact up to date.
- Large content reaches the engine through a streaming hasher in the ABI or a file content
  property (ADR 0016).
- Integers and timestamps are stored so that their byte order is their numeric order, so a
  lookup's pick (the greatest or least by such a property) is one index step. A missing value loses
  to any other, and facts that tie for the pick count as several matches. Picks by other
  types, or by recording order, are not offered in v1: string bytes sort unlike human order,
  hashes have no order, and recording order can flip between rescans.
- A timestamp is an instant: 64-bit ticks of 100 ns since 1970 in UTC, matching .NET ticks. An
  offset is not kept; a host that needs one stores it as its own property.
- No floating-point properties in v1; hosts encode them as strings or bytes.
- No "rerun on any new version" dependency: outputs refer to facts by key, never by version id, so
  re-recording identical values changes nothing a consumer read. If a real case appears, add a
  dependency whose observed hash is the version id.
- In v1 the engine shows bytes properties as hex; host-registered formatters (with host context)
  come later.

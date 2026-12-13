---
status: proposed
---

# The engine hashes declared properties

Each fact kind declares typed properties (integer, string, bytes, bool). The host passes a fact
version's property values to the engine, which hashes each with BLAKE3-256 (type and property mixed
in) and derives a projection's hash from its properties' hashes. Observations keep the projection
hash they saw, so staleness is one fixed-size equality test and never needs old values. Values are
also stored readable by default, for matching lookups and debugging; a property can opt out (large
or private content), and content passed through the streaming hasher is never stored.

## Considered Options

- **Store observed values**: a 5 MB scan copied per consumer, old payloads pinned by history, and
  no compact index for the frontier query.
- **Host computes projection hashes**: whoever records a fact must know every consumer's
  projection, every binding re-implements canonical hashing, and the engine cannot check it.
- **Non-cryptographic hash (xxh3)**: faster, but reading files dominates either way, and BLAKE3
  also resists crafted collisions at no measurable cost.

## Consequences

- A collision can only hide a change (a missed recompute), never cause one, and is negligible at
  256 bits. The realistic risk is non-canonical encoding by the host, which causes needless
  recomputes, not loops.
- Per-property hashes are kept for each version, so a projection declared later needs no
  re-recording.
- Large content reaches the engine through a streaming hasher in the ABI or a host-chosen stand-in
  (such as size and modification time) in an ordinary property.
- No floating-point properties in v1; hosts encode them as strings or bytes.
- No "rerun on any new version" dependency: outputs refer to facts by key, never by version id, so
  re-recording identical values changes nothing a consumer read. If a real case appears, add a
  dependency whose observed hash is the version id.
- In v1 the engine shows bytes properties as hex; host-registered formatters (with host context)
  come later.

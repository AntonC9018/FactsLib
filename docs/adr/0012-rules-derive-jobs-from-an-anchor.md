---
status: accepted
---

# Rules derive their jobs from an anchor

Each rule declares one anchor: a dependency on a fact kind giving exactly one job per current fact
of that kind, keyed by that fact's key (one extraction job per scanned image). A rule without an
anchor is a singleton, with one job per partition. Every other dependency is a lookup matched
against the anchor or earlier lookups, so jobs never come from combinations of facts. The engine
thus knows every job that should exist, including ones that never ran, without the host listing
them.

## Considered Options

- **Host lists job keys** (register and unregister, or a full key set per run): the listing code
  reads unrecorded facts, so their changes do not re-run it; a forgotten key is silently missed,
  and partial runs need careful add and remove calls.
- **Keys from requests** (Salsa, Shake, Bazel): unrequested jobs do not exist, so a complete
  frontier needs a root listing everything, which is the first option again.
- **One job per combination of several anchors**: no pipeline needs it, and job counts multiply.

## Consequences

- A job whose anchor has no current version is orphaned: it leaves the frontier and its outputs
  stop being current (ADR 0013).
- Keys that need host logic come from a job that outputs key facts, which another rule anchors on.
- A rule whose jobs come from either of two kinds (an uploaded image or a split PDF page) is two
  rules writing the same kind; if both output one key, they queue for it (ADR 0025).
- Rules where a fact kind can reach itself are rejected at declaration; diamonds are allowed.

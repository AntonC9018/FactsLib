---
status: proposed
---

# Rules derive their jobs from an anchor

Each rule declares one anchor: a dependency on a fact kind such that there is exactly one job per
current fact of that kind, keyed by that fact's key (one extraction job per scanned image). A rule
without an anchor is a singleton, with exactly one job per scope. Every other dependency is a
lookup matched against the anchor or earlier lookups, so jobs never come from combinations of
facts. The engine therefore knows every job that should exist, including ones that never ran,
without the host listing them.

## Considered Options

- **Host lists job keys** (register and unregister, or a full key set per run): the listing code
  reads facts that nobody records, so a change to them does not re-run it; a forgotten key is
  missed silently, and partial runs need careful add/remove calls.
- **Keys from requests** (Salsa, Shake, Bazel): jobs nobody asked for do not exist, so there is no
  complete frontier without a root that lists everything, which is the first option again.
- **One job per combination of several anchors**: no pipeline needs it, and job counts multiply.

## Consequences

- A job whose anchor fact is retracted is orphaned: it leaves the frontier and its outputs are due
  for retraction (#12); reactions such as deleting files are #22.
- Keys that need host logic come from a job that outputs key facts, which another rule anchors on.
- A rule whose jobs come from either of two kinds (an uploaded image or a split PDF page) is two
  rules writing the same kind; conflicts between producers are #23.
- Rules where a fact kind can reach itself are rejected when declared; diamonds are allowed.

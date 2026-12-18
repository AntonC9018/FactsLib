---
status: accepted
---

# Set lookups give a job every matching fact

Attributing a scanned page to a student can need every page of its PDF: a page without a name
belongs to the last named page before it, however far back. A set lookup therefore gives a job every
current fact that matches, where an ordinary lookup fails on several. It finds them by equality, or
by matching the facts an earlier dependency found, such as the classification of each page.

## Considered Options

- **Lookups for a fixed number of earlier pages**: breaks at the first longer document.
- **"The nearest earlier page with a name"**: a "less than" condition and a pick would do for this
  case, but not for collecting all pages of a student.
- **An anchor on the list itself** (one job per finished split, with an engine-made list fact or
  collection id): needs a second kind of anchor, and facts entered by hand belong to no list. The
  pages' keys already name their PDF, so anchoring on the PDF and finding its pages is enough. A
  failed split is covered by a blocking condition (ADR 0028).
- **Matching through the jobs that made the facts**: a classification entered by hand has no job,
  and one job may classify a whole PDF.
- **One hash for the whole set as its observation**: closures and reports could not tell which
  facts a job read or which one changed.

## Consequences

- Finding nothing is a valid result, as is finding one fact.
- A match finds the facts that hold the key of a fact the earlier dependency found. It is equality
  on the key's properties, so a fact entered by hand matches like any other. A fact that matches
  several times is in the set once.
- Only a match may build on a set. A lookup that searches with a property of a set's facts is
  rejected at declaration, since the property has no single value.
- An observation of a set records each fact it found with its projection, or that it found none. The
  job is stale when a fact joins or leaves the set, or the projection of one changes.
- A set has no guaranteed order, and order never makes a job stale, so a job that needs an order
  sorts. For tests, a host can open the engine with a shuffle seed: every set then comes in a random
  order that the same seed repeats.
- Facts several jobs output need no special handling: a set holds the version consumers get (ADR
  0025).
- A list that could lack an item should say so in the data. A classify job outputs "useless" for a
  blank page instead of nothing, so a missing classification always means it is not done yet.
- Rules cannot declare an order in v1 (#62).

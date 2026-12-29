---
status: accepted
---

# Set lookups give a job every matching fact

Attributing a scanned page to a student can need every page of its PDF: a page without a name
belongs to the last named page before it, however far back. A set lookup therefore gives a job every
current fact that matches, where an ordinary lookup fails on several. It finds them by
the conditions of any lookup, or by matching the facts an earlier set lookup found, such as the
classification of each page.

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
- **Match by the key alone**: covers the example, but not a fact that belongs to another by its
  other properties, such as a grade to an exam of the same course and year. A short form for keys
  can be added later (#114).
- **Conditions between two sets**: the engine would have to choose which pairs of facts to read, and
  a blocking condition could not say which of the two is unmatched (#115).

## Consequences

- A match compares properties, never the jobs that made the facts, so a fact entered by hand matches
  like any other.
- Each match is checked on its own. The engine can therefore search with one set after the other,
  and the cost does not grow with the pairs of their facts. For the same reason, it searches only by
  what a match compares with `==`, and checks what it compares with `!=` itself.
- The compared properties of a match join the projection of the found facts. Otherwise a fact could
  move from one fact of the earlier set to another without making the job stale.
- A set holds the version consumers get, so facts that several jobs output need no special
  handling (ADR 0025).
- A set that many jobs read is saved for each of them, which gets slow with many jobs (ADR 0033).
- Rules cannot declare an order in v1 (#62). Order never makes a job stale, so a job that needs one
  sorts.

Behaviour: [Set lookups and blocking conditions](../guide/07-set-lookups.md).

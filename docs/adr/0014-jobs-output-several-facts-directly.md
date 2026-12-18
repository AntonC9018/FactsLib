---
status: accepted
---

# Jobs output several facts directly

A job's result may hold any number of facts of the rule's declared output kinds, such as
`Page(ivanov.pdf, 1)` to `Page(ivanov.pdf, 10)` from one split. Each output kind declares a
cardinality (one, optional or many), checked when the result is submitted. The engine has no list
facts, no links between outputs and no list-typed properties: the job (rule and job key) already
groups its outputs, and a summary fact such as `Pages(ivanov.pdf)` is just another output.

## Considered Options

- **One output per job, pages in a list property**: pages are not facts, so nothing anchors on a
  page; re-scanning one page re-runs extraction for all ten.
- **Host splits outside the engine**: pages become input facts, so a new PDF version never makes
  the split stale and orphaning cannot hide pages of a deleted PDF.
- **Fixed fan-out declared on the rule**: the page count is unknown until the PDF is opened, and
  every page job re-parses the same PDF.
- **List fact with linked entries**: a second grouping beside the job, with its own retraction and
  orphaning rules, needed only to project "entry n" or to read the whole list; the first is a lookup
  by key, the second a set lookup (ADR 0027).

## Consequences

- A result applies as one unit; per-output failure is a later idea.

Behaviour: [Rules and jobs](../guide/03-rules-and-jobs.md), [Removal](../guide/08-removal.md).

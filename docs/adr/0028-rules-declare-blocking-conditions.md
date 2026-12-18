---
status: accepted
---

# Rules declare when missing facts block a job

A job that reads several facts can be wrong when one is missing: without the classification of a
title page, the pages after it go to the previous student. A rule can therefore declare blocking
conditions on its lookups. While one is not met, the job is blocked and the report names what is
missing. Without conditions, a job runs with what is there.

## Considered Options

- **The job checks and fails**: adds a failure for a job that was only too early, and every rule has
  to remember the check.
- **A separate "not ready" result**: a new job state, although blocked already fits.
- **Always wait for every job that might add a fact**: one unreadable scan would hold up every
  student.
- **Run once a number or share of the facts is there**: no rule needs it, and a job can count.

## The conditions

- **Missing**: a lookup found nothing. C# takes this from the input's type: `Student` blocks and
  `Student?` runs with null. Projects without nullable reference types call a method instead.
- **Empty**: a set lookup found nothing, such as the pages of a PDF whose split failed.
- **Unmatched**: a fact of the earlier dependency has no match, such as a page without a
  classification. It holds when there are no facts to match, so it often goes with "empty".
- **Blocking mode**: a lookup can name the `BlockingMode` it needs (ADR 0026). The stricter of the
  rule's and the query's applies, so a query can tighten a rule but never loosen it.

## Consequences

- A lookup that blocks when it finds nothing cannot search with a property of a lookup that may be
  missing, such as a required supervisor found through a `Student?`. Without the student there is
  no supervisor, so the job would never run and the `?` would mean nothing. This is rejected at
  declaration.
- `BlockedJobs.Include` lists jobs that their rule's conditions or blocking mode block, with the
  reason, but a claim never takes them. The host's code can rely on what its rule declares.
- A blocked job keeps its old outputs current. If a student who left should disappear from them, the
  lookup must allow a missing student so that the job runs again.
- Conditions say when a job runs, not what it reads, so changing one does not raise the declaration
  version. `Migrate` saves the change.
- A missing, empty or unmatched condition also applies to finished jobs. One that ran with a gap
  that is still there becomes stale and blocked; the others stay up to date. Nothing extra is
  stored: while its inputs are unchanged, checking now gives the answer it would have given then. A
  changed blocking mode leaves finished jobs alone.
- Several matches of an ordinary lookup still fail the job.

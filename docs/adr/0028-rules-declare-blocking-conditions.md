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
- **Skip facts with a null silently, or always wait for them**: both are right for some rule. A
  match therefore has a condition for each.

## Consequences

- A match that waits for unmatched facts counts only the facts that the job gets. Otherwise the job
  could run with a set that lacks one.
- No option can make a job run against its rule's conditions, so the host's code can rely on what
  its rule declares.
- Conditions say when a job runs, not what it reads, so they are not part of the saved declarations.
  Changing one needs no `Migrate`. Nothing extra is stored for finished jobs: while their inputs
  are unchanged, checking now gives the answer they would have given then.
- The jobs that a lookup waits for are joined with those that a query asks for (ADR 0026), so a
  query can add some but never take any away.

Behaviour: [Set lookups and blocking conditions](../guide/07-set-lookups.md),
[Lookups](../guide/06-lookups.md),
[Running part of the work](../guide/13-running-part-of-the-work.md).

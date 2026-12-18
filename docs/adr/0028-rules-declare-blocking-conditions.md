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

## Consequences

- No option can make a job run against its rule's conditions, so the host's code can rely on what
  its rule declares.
- Conditions say when a job runs, not what it reads, so changing one does not raise the declaration
  version. `Migrate` saves the change. Nothing extra is stored for finished jobs: while their
  inputs are unchanged, checking now gives the answer they would have given then.
- A query can tighten a rule's blocking mode (ADR 0026) but never loosen it.

Behaviour: [Set lookups and blocking conditions](../guide/07-set-lookups.md),
[Lookups](../guide/06-lookups.md),
[Running part of the work](../guide/13-running-part-of-the-work.md).

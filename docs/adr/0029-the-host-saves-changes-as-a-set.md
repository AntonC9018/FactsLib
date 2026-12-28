---
status: accepted
---

# The host saves its changes as a set

The host adds input facts, retractions, rescans, manual entries and rerun requests to a change set,
which is only in memory, apart from files for manual entries (ADR 0020). `Save` writes all of them
in one transaction. No call writes a single change directly, so it is always visible where data is
written and what is saved together.

## Considered Options

- **Each call writes by itself**: a loop over a folder becomes one transaction per file, and a crash
  in the middle saves half of a change.
- **An open database transaction**: the host hashes files while it collects changes, which would
  block other writers for that long.

## Consequences

- Queries do not see a change set until it is saved.
- Changes that are never saved are lost without an error, and so are their files.
- Results of jobs are not part of a change set. They are saved with their chunk (ADR 0019).
- Adding a change cannot check the database, so errors such as a rerun of a job that does not exist
  come from `Save`.

Behaviour: [Facts](../guide/02-facts.md), [Corrections and reruns](../guide/12-corrections.md).

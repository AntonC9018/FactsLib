---
status: proposed
---

# Staleness is derived from persisted state; flushing only persists

Execution works with two queues: jobs to run (the frontier) and pending updates (new input facts
and job results). Flushing writes the pending updates to storage and does not have to compute
anything. What is stale is always derivable from persisted state alone; any in-memory record of
"what changed" is a cache that can be thrown away and rebuilt.

## Considered Options

- **Keep a change log or dirty set as the source of truth**: cheaper queries, but goes wrong when
  storage changes outside the process, after a restart, or when a run crashes between flushes.

## Consequences

- Recovering from a crash means recomputing the frontier from storage; unflushed results are
  simply redone.
- Storage must hold enough to compare "what a fact was built from" against "what is current now"
  without asking the host.
- A flush is all-or-nothing. In v1 it always checks that each result's observations still match
  current state (a new version with an unchanged projection still matches); a stale result is kept
  as a historical version but not made current. Making that check host-configurable is left for
  later.
- Each pass of execution is recorded as a run (start, end, status) so unfinished runs are
  reported on startup. Host-side effects must be idempotent so a failed run can simply be redone.

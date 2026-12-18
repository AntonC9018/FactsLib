---
status: accepted
---

# Host side effects are repeatable; attempt starts are persisted first

A job runs at least once per input state, never exactly once: a crash, failure or rejected result
leads to another attempt. Every host side effect must therefore be safe to repeat. Files are, since
each attempt writes to its own folder (ADR 0020). Before the host executes a chunk of jobs, the
engine persists one attempt start record for each job in the chunk. A job whose latest attempt has
no accepted result is stale, so an interrupted or failed attempt cannot leave its effects behind an
up-to-date job.

## Considered Options

- **No attempt record**: extraction v1 uploads ZIP₁; v2's attempt uploads ZIP₂ and fails; v3
  reverts to v1's projection, so the upload job looks up to date while ZIP₂ is on the server.
- **Record the start just before the first visible change**: saves a rerun after attempts that fail
  early, but needs a call into the engine in the middle of every job, and a job with many effects
  is not atomic even then.

## Consequences

- Attempt starts are written once per chunk, before execution, outside the flush, like run
  records; custom storage implements them too. No rule opts out (ADR 0019): without the record, a
  job that changes something outside and then crashes before the flush can look up to date later,
  and no write order prevents that.
- Effects that are not files, such as emails or uploads, are made idempotent by the host or run
  after the flush; the engine adds nothing for them.
- An edited published file never becomes a manual entry by itself; the host records one, perhaps
  after asking the user.
- Changes upstream during a pass need nothing new: the flush check covers a job's own
  observations, and the next frontier query finds the stale upstream job and blocks what depends
  on it.
- The claim records the starts and issues the attempt ids (ADR 0019).
- Jobs that patch their previous files, given their previous outputs and the dependencies that
  changed since the last accepted attempt, are a later idea.

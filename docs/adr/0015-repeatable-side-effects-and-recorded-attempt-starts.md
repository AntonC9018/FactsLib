---
status: proposed
---

# Host side effects are repeatable; attempt starts are persisted first

A job runs at least once per input state, never exactly once: a crash, failure or rejected result
leads to another attempt. Every host side effect must therefore be safe to repeat. Files a job
writes, such as a student's ZIP, are named by job identity (rule and job key), so a rerun replaces
them. Before the host executes a chunk of jobs, the engine persists one attempt start record for
each job in the chunk. A job whose latest attempt has no accepted result is stale, so an interrupted
or failed attempt cannot leave its files behind an up-to-date job.

## Considered Options

- **No attempt record**: extraction v1 builds ZIP₁; v2's attempt writes ZIP₂ and fails; v3
  reverts to v1's projection, so the package job looks up to date while ZIP₂ is on disk.
- **Record the start just before the first visible change** (such as the rename of a temp file):
  saves a rerun after attempts that fail early, but needs a call into the engine in the middle of
  every job. A job with many outputs renames many files, so even that window is not atomic.
- **Input fingerprints or versioned output paths**: let the host detect or keep old files, but
  the engine has no use for them and old files are not kept.

## Consequences

- Attempt starts are written once per chunk, before execution, outside the flush, like run
  records; custom storage implements them too. A rule may opt out only when nothing outside the
  engine depends on its side effects: without the record, a job that renames its file and then
  crashes before the flush can look up to date later, and no write order prevents that.
- Writing a temp file and renaming it is recommended, so people and host code outside the engine
  never see a broken file.
- Cancelling a run mid-chunk leaves the jobs that never ran with an unfinished attempt; whether
  frontier queries in the same run skip them, like failed jobs, is for the execution API (#21).
- Effects that are not files, such as emails or uploads, are made idempotent by the host or run
  after the flush; the engine adds nothing for them.
- An edited file never becomes an override by itself; the host records one, perhaps after
  asking the user.
- Changes upstream during a pass need nothing new: the flush check covers a job's own
  observations, and the next frontier query finds the stale upstream job and blocks what depends
  on it.
- Attempt identity and the API for recording starts belong to the execution API (#21).
- Jobs that patch their previous files, given their previous outputs and the dependencies that
  changed since the last accepted attempt, are a later idea.

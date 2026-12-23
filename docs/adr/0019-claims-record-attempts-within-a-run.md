---
status: accepted
---

# Claiming records attempts; a run is open while its process holds a lock

A host takes work by claiming a chunk of the frontier within a run. The claim writes one attempt
per job, with its id and observations, before any host code runs. The chunk's end writes how each
attempt ended. Every id in a log therefore leads to a record showing what the job read, even after
a crash.

## Considered Options

- **Record when the host begins each job**: tells jobs that really ran from those that never
  started, but hosts run a chunk's jobs in parallel, so the engine cannot see when one begins.
- **Let pure rules skip the record at the claim**: saves one small write per chunk, but leaves ids
  in logs that lead nowhere after a crash and may be issued again.
- **Detect a dead run by timeout or a `force` option**: a long OCR job or a sleeping laptop looks
  dead, and `force` gets used while the other run is alive.
- **Store why each job ran**: the frontier stops at the first reason it finds, so the stored
  reason could be incomplete.

## Consequences

- A partition has at most one open run and one open chunk. Several at once is a later idea (#40).
  The lock file is in the engine folder (ADR 0020), one per partition. It is never deleted, or two
  processes could each lock a file of the same name.
- Starting a run saves a dead one as interrupted, without an end time, since nobody knows it.
- Recording results is thread-safe, since the host may run a chunk's jobs in parallel. Recording
  after the chunk ended is an error. If the flush when leaving a chunk without `Finish` fails, the
  host still sees the error that ended the chunk.
- A run's ending never affects staleness, and its counts come from its attempts.
- Only the engine sets a failure's kind: host failure, no result recorded, or several matches. A
  job whose lookup finds several facts gets an attempt that fails at the claim and never reaches
  the host. Typed failures are a later idea (#48).
- If the previous attempt of a job was pruned, why the job ran is unknown.
- Every fact version stores its time and the attempt or run it was written through, if any.
- `attempt.LogScope` leaves out the job key, which may contain private data.

Behaviour: [Running](../guide/04-running.md), [Queries](../guide/11-queries.md).

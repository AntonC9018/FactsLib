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

- Reading needs no run; `QueryFrontier` claims nothing. Only a frontier obtained from a run can be
  claimed from.
- A partition has at most one open run and one open chunk. A second `StartRun` fails at once and
  names the open run. Several at once is a later idea (#40).
- An open run holds a lock file in the engine folder (ADR 0020), one per partition. The operating system
  releases it when the process dies, so a run without an end whose lock is free is interrupted.
  The database and the engine folder must be on a local disk.
- The host may execute a chunk's jobs in parallel, so recording results is thread-safe. Recording
  after the chunk ended is an error.
- `Finish` on a chunk flushes all its results and failures. A job with nothing recorded failed with
  "no result recorded", or was cancelled if the claim's token was. Leaving the chunk without
  `Finish` flushes the same way and cancels the rest; if that flush fails, the error that ended the
  chunk is still the one the host sees.
- `Finish` on a run means the pass reached its end, even if jobs failed; leaving without it means
  cancelled. A run's ending never affects staleness, and its counts come from its attempts.
- Later runs offer cancelled and interrupted jobs again; the same run does so only if their inputs
  changed. The frontier's option for failed jobs covers only failed ones. Records of cancelled and
  interrupted attempts are kept.
- A failure has a kind, a message and optional plain-text details. Only the engine sets the kind:
  host failure, no result recorded, or several matches. A job whose lookup finds several facts
  gets an attempt that fails at the claim and never reaches the host. Typed failures are a later
  idea (#48).
- Why a job ran is worked out on request, by comparing its observations and rule versions with
  those of the job's previous attempt. When that one was pruned, the reason is unknown.
- Every fact version stores its time, its attempt or the run it was written through, if any, and an
  optional plain-text note from the host, such as why a manual entry was made. A note never affects
  staleness, and a note on an unchanged value creates no version.
- V1 trace queries are the runs of a partition, the attempts of a run by how they ended, the
  attempts of a job, and one attempt by id.
- `attempt.LogScope` holds the run id, attempt id and rule name for the host's logger. It leaves out
  the job key, which may contain private data.

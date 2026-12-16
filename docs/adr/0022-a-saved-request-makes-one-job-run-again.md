---
status: accepted
---

# A saved request makes one job run again

A user can ask for a job to run again although none of its inputs changed, for example when OCR gave
a poor result without failing. The engine saves a rerun request for that job. The job is stale
until an attempt claimed after the request is accepted, and its old outputs stay current until then.

## Considered Options

- **Raise the rule's implementation version**: reruns every job of the rule.
- **The host runs the job itself and submits the result**: results are only accepted from claimed
  attempts (ADR 0019), and an up-to-date job is never on the frontier.
- **An option on the frontier that also offers up-to-date jobs**: nothing is saved, so a crash or a
  failed attempt loses the request.

## Consequences

- Staleness still comes from persisted state alone (ADR 0009). The request stores the job's latest
  attempt at that moment, so deciding whether a later one answered it needs no clock.
- A result from an attempt that was already running when the request was made is accepted as usual,
  but does not answer the request.
- A request only marks the job. The next pass runs it, or the host limits a pass to it with a
  closure and a choice of rules (ADR 0021).
- Jobs downstream are potentially affected meanwhile. If the new result is the same where they read
  it, they do not run.
- A request ends the failed state, like a changed input. If the new attempt fails too, the job is
  failed again and waits like any other failure.
- An overridden job stays off the frontier; its request waits until the override is dropped.
- Requests take several job keys of one rule at once and an optional note, and work while a run is
  open. Asking for a job that does not exist, because its anchor is not current, is an error.
- Requests are kept, so why an attempt ran can still be worked out later.

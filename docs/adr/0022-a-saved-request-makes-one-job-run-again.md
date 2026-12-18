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
- The host can limit a pass to the job with a closure and a choice of rules (ADR 0021).

Behaviour: [Corrections and reruns](../guide/12-corrections.md).

---
status: accepted
---

# Users can enter derived facts by hand

A user can enter a version of a derived fact, such as a corrected title or an edited ZIP. It belongs
to the fact, not to a job: consumers get it ahead of whatever jobs output for that key, until the
user withdraws it. Jobs keep running underneath and never change it. No job needs to output the
fact at all, so a title can be typed in after OCR failed.

## Considered Options

- **Override a job's output and keep the job from running** (this ADR before): one overridden output
  freezes all other outputs of its job, and the user compares their value with an outdated one. It
  protected the override from reruns, which per-job candidates (ADR 0025) and attempt folders (ADR
  0020) now do.
- **Hide the entry while no job outputs the fact**: removing the source then removes everything
  built from it, but a fact no job ever output could not be entered.

## Consequences

- A manual entry is a version row without a job, marked current in its kind's table. There is no
  separate table of entries.
- When and why an entry was withdrawn is not recorded in v1 (#60).
- Generic audit metadata (who, when, which run created a version) stays separate from the domain's
  notion of where a value came from, to avoid contradictory states.

Behaviour: [Corrections and reruns](../guide/12-corrections.md).

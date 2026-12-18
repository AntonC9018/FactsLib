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
  separate table of entries. Reads return that row if there is one, otherwise the holder's.
- Entering again replaces the row and always writes a version, even with the same value.
  Withdrawing only clears the mark, so the holder's version shows at once, and consumers are
  compared as after any change. When and why it was withdrawn is not recorded in v1 (#60).
- An entry may be a retraction ("this page is junk"), the only way a user retracts a derived fact.
- Jobs may anchor on a manually entered fact. It has no anchor chain of its own (ADR 0013).
- A consumer that read a manual entry is not blocked by the jobs underneath, even failing ones.
- The row names the holder's version at the time of entry, or none. A drift record, computed on
  query, reports the entry when the holder's content now differs from that, including when a
  holder appeared or none is left, unless it now equals the entry. Entering again clears the report.
- The entry outlives its sources: after a student's PDFs are removed, the title entered by hand and
  everything built from it stay until the user withdraws it. The drift record points this out.
- An entered file gets its own copy (ADR 0020).
- Generic audit metadata (who, when, which run created a version) stays separate from the domain's
  notion of where a value came from, to avoid contradictory states.

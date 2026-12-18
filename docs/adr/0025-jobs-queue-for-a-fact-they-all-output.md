---
status: accepted
---

# Jobs that output the same fact queue for it

Two jobs, of one rule or of two, may output the same key: `ivanov.pdf` and `ivanov_v2.pdf` both
contain a title page, so job A on `(ivanov.pdf, 1)` and job B on `(ivanov_v2.pdf, 1)` both output
`Title(1234)`. Each job keeps its own candidate. The job that joined first holds the fact and
consumers get its version; the others are held back. Such a collision is reported, not an error, and
makes nothing rerun.

## Considered Options

- **Fail the second job**: discards finished work, reruns it later to take over the key, and
  confuses "B failed" with "someone else holds B's key".
- **The newest result wins**: the value depends on which job happened to rerun last, and consumers
  go stale each time.
- **Declared precedence and user picks**: left for v2 (#59); both only add orderings before this
  one.

When one source is authoritative, there is no collision to model: make the other its own fact kind
and compare the two in a rule.

## How the holder is found

- A candidate is live while its job is not orphaned (ADR 0013) and its latest accepted result
  outputs the key. Omitting the key retracts only that job's candidate.
- Each version row stores `joined_at`, a flush number. The flush copies it from the version it
  replaces (same fact and same job, or the previous manual entry) if that was marked current and had
  content; otherwise it writes its own number.
- A candidate's place is the larger of its `joined_at` and the place of its job's anchor fact. A
  fact's place is the smallest among its live candidates and manual entry, so entering a value by
  hand does not cost the jobs below it their place.
- The kind's view already joins up the anchor chain, so it works out the places on read and takes
  the smallest. Ties go to rule order, then job key.
- An input fact's place is its own `joined_at`, and so is the place of a singleton's candidate.
- A candidate can move back without dropping out: when its anchor fact passes from a holder at place
  3 to one at 6, its own place becomes at least 6. This is rare and accepted, since preventing it
  would mean writing rows when a job is orphaned. In the same way, withdrawing a manual entry
  without content gives the jobs below it their old places back.
- For example, A joined at flush 3 and B at 6, so A holds. Removing `ivanov.pdf` writes nothing
  to `Title`, yet B now holds. The PDF returns at flush 8, so A's place is 8 and B keeps the fact.
  A rerun that changes a title never changes the holder.

## Consequences

- A manual entry ranks above every candidate (ADR 0006).
- Only the holder's job can block a consumer or make it potentially affected. A held-back job cannot
  change what the consumer reads while the holder is live.
- A collision is every key with more than one live candidate. Its report, computed on query and
  never stored, names the holder and the held-back candidates and says whether their values differ
  and whether a manual entry covers them, so the host decides which to show.
- Lookups and listings see only the version consumers get, so a collision never counts as several
  matches.

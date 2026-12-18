---
status: accepted
---

# Jobs that output the same fact queue for it

Two jobs, of one rule or of two, may output the same key. Each job keeps its own candidate. The job
that joined first holds the fact and consumers get its version. The others are held back. Such a
collision is reported, not an error, and makes nothing rerun.

## Considered Options

- **Fail the second job**: discards finished work, reruns it later to take over the key, and
  confuses "B failed" with "someone else holds B's key".
- **The newest result wins**: the value depends on which job happened to rerun last, and consumers
  go stale each time.
- **Declared precedence and user picks**: left for v2 (#59). Both only add orderings before this
  one.

When one source is authoritative, there is no collision to model: make the other its own fact kind
and compare the two in a rule.

## Consequences

- The order is stored as a flush number on each version, and the holder is worked out on read from
  the kind's view, which already joins up the anchor chain. A job's anchor can move to a later
  holder, so the job's place can move back without it dropping out. This is rare and accepted,
  since preventing it would mean writing rows whenever a job is orphaned.
- A held-back job cannot change what a consumer reads while the holder is live, so only the
  holder's job blocks a consumer or makes it potentially affected (ADR 0006 ranks a manual entry
  above every candidate).
- The collision report is computed on query and never stored, so the host decides which to show.

Behaviour: [Collisions](../guide/14-collisions.md).

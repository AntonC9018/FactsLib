---
status: accepted
---

# A set that many jobs read is saved for each job

A set lookup saves one observation for each fact it found (ADR 0027). That was decided for a job
that reads its own facts, such as the pages of its PDF. If every job of a rule reads the same set,
such as all students, the same list is saved once for each job, and every check reads it all back.
The cost is then the number of jobs times the number of facts. V1 keeps it this way: such a rule can
nearly always be split so that no job reads the whole set, which also makes fewer jobs run again.

## What it costs

Asking what is stale with nothing to do, for a cohort where each thesis and each scan reads all
students. The numbers come from a generated copy of the thesis pipeline and are only to be compared
with each other.

| Students | With the shared sets | Without them |
| --- | --- | --- |
| 300 | 0.6 s | 0.3 s |
| 600 | 1.7 s | 0.5 s |
| 1,200 | 6.8 s | 1.1 s |

With 600 students and 600 theses, the jobs of one such rule save 360,000 observations. Reading them
takes most of the time. Finding the students once for all jobs takes less than a millisecond.

A changed or added student also makes every one of these jobs run again.

## How to split such a rule

- **A lookup that finds fewer facts**: compare a property with `==`, so that an index narrows the
  search.
- **A rule without an anchor** that reads the set once and outputs what each job needs: a rank for
  each student out of all grades, or one fact with a small list, such as the templates of all forms.
  Each job then reads one fact. If all jobs read the same fact, they all still run again when it
  changes.

Two cases remain. One is a search that `==` cannot express, such as a name that OCR misread. The
other is comparing every fact with every other in a way that no index narrows. That work grows with
the pairs of facts by itself.

## Considered Options

- **Save each different set once, and only its hash for each job**: a check hashes the current set
  once and compares the hashes. The saved set still tells which fact changed. It helps every rule
  that nobody split, but all jobs still run again after any change.
- **Save only a hash of the set**: rejected in ADR 0027, since closures and reports could not tell
  which facts a job read or which one changed. No more jobs would run than now, since any change to
  a set already makes its job stale. It could be a choice for each lookup.
- **A fact for each search key of a name**, matched with `==`: the names of 600 students and 600
  theses give 340,000 facts when two words of a name must match with a few letters missing. The jobs
  then save 200,000 observations, so little is gained.
- **A function that compares two values inside the database**: no index helps, so every check calls
  it for each pair of a job and a fact.
- **An index of the pieces of a text**, such as all its groups of three letters: in a test with
  made-up names, a job got about 22 of 600 students, always with the right one, and each name took
  18 small index rows. The engine has no such search yet. It would come from a plugin, whose design
  is open.

## Consequences

- A rule whose jobs all read a large set works, but slows down every check once it has several
  hundred jobs.

Behaviour: [Set lookups and blocking conditions](../guide/07-set-lookups.md).

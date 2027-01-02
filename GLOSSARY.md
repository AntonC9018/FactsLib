# FactsLib

An engine that records facts and their dependencies, and works out what to recompute after a
change.

## Language

### Facts

**Fact**:
A logical piece of data identified by its fact kind and key, such as the extraction for one
student. Its value changes as new fact versions are recorded.
_Avoid_: slot, cell

**Fact version**:
One immutable value of a fact, with its own identity. A fact's versions form its history.

**Current version**:
The fact version consumers get: the manual entry if there is one, otherwise the holder's output;
not necessarily the newest. A fact has none while it is retracted or has neither.
_Avoid_: latest version

**Fact kind**:
The category of a fact, such as a scanned image, an extraction or a thesis assignment.
_Avoid_: type, table, category

**Key**:
The fact's own properties that identify it within its fact kind, such as an image path or a
student number. Changing them makes a different fact, not a new version, so a value that may be
corrected later, such as a student's name, should not be part of the key.
_Avoid_: id (an id identifies a fact version)

**Property**:
A named part of a fact's content, declared once per fact kind, such as an extraction's student
name or orientation. A fact version's content is its property values.
_Avoid_: field, attribute, component, column

**Computed property**:
A named value calculated by a host function from a fact's properties, such as a page assignment's
slot from its document type and language. Lookups and projections use it like a property, but no
fact version records it.
_Avoid_: shadow property, virtual column

**Fingerprint**:
What the engine compares for one property value: the value itself when it is short, otherwise its
hash. A private property's fingerprint is always its hash. Equal values have equal fingerprints
across fact kinds, as long as both properties are private or neither is.
_Avoid_: comparison value, hash (a hash is only the long case)

**Input fact**:
A fact recorded from outside the engine, such as a file or a setting. A fact kind holds only input
facts or only derived facts.
_Avoid_: source fact, root fact

**Derived fact**:
A fact of a kind that rules output. Jobs produce its versions from other facts, and a user may add a
manual entry.

**Partition**:
A named, self-contained part of the facts and jobs, such as one year's thesis batch. The same key
in two partitions names two different facts, and nothing in one partition depends on another, so
writers in different partitions never conflict.
_Avoid_: scope, tenant, shard

**File content**:
A property value describing a file: its path in an input folder, or the name that a job or change
set wrote it with, its size, its modification time and a hash of its content. The hash is recomputed
only when size or modification time change; projections see only the hash.
_Avoid_: file type, fingerprint, stamp

**Input folder**:
A folder of files the host records as input facts, such as the year's scans. Declared once under a
name; its location is given per partition and can change without changing any fact.
_Avoid_: root, base path

**Files folder**:
Where the engine keeps the files that jobs and change sets wrote, by default next to the database.
It has the same random id as its database. Users do not browse it; publishing fills an output
folder for them.
_Avoid_: storage folder

**Output folder**:
A folder that the user browses, which publishing keeps the same as the files of the current facts.
Declared once under a name, with the file properties that go into it; its location is given per
partition and is not saved.
_Avoid_: published folder, target folder

**Change set**:
Changes from the host that are saved together in one transaction: input facts, retractions, rescans,
manual entries and rerun requests. It is only in memory until saved, apart from files that it wrote
for manual entries, which are deleted if no saved entry has them. Results of jobs are not part of
one; they are saved with their chunk.
_Avoid_: batch, unit of work, transaction

**File set**:
The files that one change set writes, in a folder of their own.
_Avoid_: file batch, file store

**Retraction**:
A fact version without content: the fact no longer applies and nothing is current in its place.
The host retracts input facts, a job retracts outputs its latest result omits, and a user retracts
a derived fact with a manual entry that has no content. A job's retraction withdraws only its own
candidate. If the fact applies again, a new version follows.
_Avoid_: deletion

**Manual entry**:
A version of a derived fact that a user entered instead of a job, such as a corrected title.
Consumers get it ahead of any job's output until the user withdraws it, and it needs no job to
output the fact at all. Jobs keep running underneath. Input facts have none; they get a new version.
_Avoid_: override, manual fact

**Unreadable**:
A fact or bookkeeping row that failed an integrity check, so the engine cannot trust its content.
Distinct from a retraction: consumers wait rather than treating the fact as missing, and the
problem is reported until a valid version replaces it.
_Avoid_: corrupt, missing, broken

**Outdated manual entry**:
A manual entry whose jobs now output something else than when the user entered it, unless they now
agree with it. The user decides whether it is still needed. Found on request, never stored.
_Avoid_: drift, stale entry

### Rules and jobs

**Host**:
The application that embeds the engine, runs its jobs and supplies its input facts.
_Avoid_: client, consumer, app

**Host function**:
A pure function supplied by the host that storage calls while answering a query, such as one that
maps a document type and language to a slot. It gives the same result for the same arguments.
_Avoid_: callback, UDF

**Rule**:
A declaration of what a job reads and which fact kinds it outputs, plus an implementation: the
host code that produces those derived facts. The host increments the implementation version when
the code changes; the engine increments the declaration version when the declaration does, except
for its blocking conditions. A change to either version makes the rule's jobs stale.
_Avoid_: derivation, transformation, builder, procedure; code version, rule version (say which)

**Job**:
One execution of a rule for one job key (its anchor fact's key). It may output several facts, such
as the pages of a split PDF, and is the unit that is up to date or stale.
_Avoid_: task, step

**Anchor**:
The dependency that decides which jobs of a rule exist: one per current fact of its fact kind,
keyed by that fact's key, such as one extraction job per scanned image. A rule without an anchor
is a singleton, with one job per partition.
_Avoid_: driver, driving fact, trigger

**Orphaned**:
A job whose anchor fact has no current version or whose rule was removed. It leaves the frontier and
its outputs stop being current without being retracted; they are current again if the anchor or the
rule returns and the job is up to date.

**Output**:
A fact version a job produced, such as one page image of a split PDF; never a file or other
host-side product.
_Avoid_: artifact, product, result

**Output set**:
The outputs of a job's latest result, across the rule's output kinds. Each output kind allows one,
at most one, or many outputs per result. A new result replaces the whole set; a failed attempt
leaves it unchanged.
_Avoid_: list fact, children

**Candidate**:
One job's version of a fact, from its latest accepted result. A fact has one per job that outputs
it, such as two scanned PDFs that both contain a student's title page. It is live while its job is
not orphaned and still outputs the fact.
_Avoid_: alternative, proposal

**Holder**:
The live candidate whose version consumers get unless there is a manual entry: the one that joined
first. One that drops out and returns joins last, and one whose anchor fact passes to a later holder
moves back with it. The others are held back.
_Avoid_: winner, owner

**Collision**:
A fact with more than one live candidate. Reported on request, never stored; it fails no job and
makes none stale.
_Avoid_: conflict, duplicate

**Dependency**:
Part of a rule's declaration naming what its jobs read: the anchor or a lookup, with a projection.
Declared once per rule, before any job runs, under a name unique within the rule.
_Avoid_: binding, edge, slot, dependency site

**Lookup**:
A dependency that finds its fact by comparing a fact kind's properties with constants or properties
the job already read, such as "the thesis assignment whose student name is the
extraction's student name". The engine resolves lookups and adds the matched properties to their
projection. Several matches fail the job unless the lookup declares picks: the greatest or least
by an integer or timestamp property, such as the latest submission date. Each further pick decides
between the facts that tie. Facts that tie in all picks count as several.

**Set lookup**:
A lookup that gives the job every fact it finds, such as all pages of one PDF, in no guaranteed
order. It may find none.
_Avoid_: collection, list, multi-lookup

**Match**:
A way for a set lookup to find the facts that belong to a fact an earlier set lookup found, such as
the classification of each page. It compares the properties of both. An unmatched fact is one of the
earlier set to which none of the found facts belongs.
_Avoid_: join, pair

**Observation**:
What one attempt of a job recorded about one dependency: the fact version it read, or that nothing
was found, with the content of the dependency's projection. A lookup's observation also records the
searched values and the outcome: nothing, the fact found or picked, or several. A set lookup's
records each fact it found.
Failed attempts record observations too. New versions never rewrite observations; only pruning
rebinds them.

**Projection**:
The properties of a fact whose changes make a consumer stale, such as an extraction's student name
and thesis title but not its orientation. The consumer may read other properties, but its output
must not depend on them, except on the key, those compared in a match and those a later lookup
searches with.
_Avoid_: effective input, view, field set

### Staleness

**Up to date**:
A job that is neither stale nor potentially affected.
_Avoid_: clean, current

**Potentially affected**:
A job that read a current output of a stale or potentially affected job, so it may need to run
again, depending on what that job produces. A lookup could also start finding a fact such a job
has yet to produce; queries count those jobs only when asked to. Computed on request, never stored.
_Avoid_: possibly affected, suspect, dirty

**Stale**:
A job that must run: it has never run, what it observed no longer matches, its rule changed, its
latest attempt has no accepted result, one of its outputs or its records is unreadable, a rerun
request is unanswered, or it ran although a blocking condition its rule has since gained is not met.
_Avoid_: dirty, invalid

**Staleness reason**:
Why a job is stale: never run; an input changed, appeared or was retracted; a lookup now picks
another fact or finds several; its rule's version changed; its latest attempt has no accepted
result; an output or a record of it is unreadable; a user requested a rerun; or its rule gained a
blocking condition that is not met. A reason explains the state and is not a state of its own.

**Rerun request**:
A user's saved request to run one job again although nothing it read changed, such as OCR that
gave a poor result. The job is stale until an attempt claimed after the request is accepted.
_Avoid_: force, invalidation

**Early cutoff**:
Stopping propagation where nothing a consumer read has changed: an extraction re-run that changes
only its orientation leaves the assignment, and everything below, up to date.

**Blocked**:
A stale job with a stale or potentially affected job upstream, so running it now may be wasted, or
one that would read an unreadable fact, or one whose rule has a blocking condition that is not met.
Upstream is judged by what the job would read now, so a job that never ran can be blocked too. A
rule or a query can also make it wait for jobs that might add a fact it searches for. Only the
holder's job counts as upstream; held-back jobs and those under a manual entry do not.
_Avoid_: waiting, pending

**Blocking condition**:
A rule's statement that a job must not run while a lookup finds nothing, leaves a fact of an earlier
set unmatched, or could still find more, such as while a page has no classification. Queries cannot
loosen it.
_Avoid_: requirement, precondition

**Failed**:
A stale job whose latest attempt failed in a run, with no change since to that attempt's
observations or its rule's version and no rerun request since. Either of these makes the failure
stale and the job merely stale again; a new fact version with an unchanged projection does not.
_Avoid_: errored, broken

**Frontier**:
The set of stale jobs. Its blocked jobs are left out of what can be claimed.
_Avoid_: dirty set

**Skipped**:
A job that a pass leaves out although something suggested it might run: it is blocked, failed
before and is not being retried, or unchanged, meaning this run rewrote something it read without
changing what it depends on. A job that was never in question is up to date, not skipped.
_Avoid_: ignored, cancelled

### Execution

**Run**:
One complete pass in which the host executes jobs, such as a full sync or a partial update, much
like a request; not a session of using the application. Claiming needs a run, reading does not, and
a partition has at most one open run. A run is finished even if some of its jobs failed, cancelled
if the host left it early, and interrupted if its process died.
_Avoid_: session

**Attempt**:
One claimed job within a run, from the claim until its chunk ends, whether or not the host got to
execute it. Claiming the job again makes a new attempt. An attempt without an accepted result
leaves the job stale.
_Avoid_: execution, try

**Cancelled**:
An attempt whose chunk ended early, before the host recorded a result or a failure for it. It may
have run in part. The job is not failed: later runs offer it again.
_Avoid_: aborted, skipped

**Interrupted**:
An attempt whose process died before its chunk ended, so nothing says how it went. Later runs
offer the job again.
_Avoid_: unfinished, crashed

**Chunk**:
Jobs of the frontier that a host takes and executes together, such as 100 extractions. It exists
only while it is worked on and is never recorded.
_Avoid_: batch, page

**Claim**:
Taking the next chunk of the frontier for execution. From then on its jobs are not up to date
until a result is accepted; their earlier outputs stay current meanwhile. Querying the frontier
claims nothing.
_Avoid_: lock, reserve, dequeue

**Publish**:
Make an output folder match the files of the current facts: copy in those that are missing or
replaced and delete those no longer current, such as the ZIP of a student who left. Files the user
edited or added are left alone, unless the host asks to overwrite edited ones. Jobs never write to
that folder themselves.
_Avoid_: export, deploy, sync

**Pending update**:
A job's recorded outputs, held in memory until its chunk ends. Input facts and manual entries are
never pending: the call that records them saves them.

**Flush**:
The all-or-nothing write of pending updates to storage.
_Avoid_: commit, save

### Queries

**Closure**:
Everything reachable from some starting facts in one direction: downstream, the jobs and facts
built from them; upstream, those they were built from. From a fact that never existed, nothing is
reachable. A job reachable from a starting fact belongs to the closure even if it also reads facts
outside it. A closure narrows what a query returns and never changes what a job sees.
_Avoid_: selection, filter, slice, subgraph

**Lineage**:
The upstream closure of some facts, shown as a graph: the fact versions, the jobs that produced
them and what each job read.

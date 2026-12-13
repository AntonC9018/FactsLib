# FactsLib

An engine that records facts and the dependencies between them, and works out what must be
recomputed after something changes.

## Language

### Facts

**Fact**:
A logical piece of data identified by its fact kind and key, such as the extraction for one
student. Its value changes over time as new fact versions are recorded.
_Avoid_: slot, cell

**Fact version**:
One immutable value of a fact, with its own identity. History is the sequence of a fact's versions.

**Current version**:
The fact version that a fact's current pointer names; not necessarily the newest one. A fact has
none while it is retracted or while the job that output it is orphaned.
_Avoid_: latest version

**Fact kind**:
The category a fact belongs to, such as a scanned image, an extraction or a thesis assignment.
_Avoid_: type, table, category

**Key**:
What identifies a fact within its fact kind: one or more of the fact's own properties, such as an
image path or a student's name and group. A change to them means a different fact, not a new
version.
_Avoid_: id (an id identifies a fact version)

**Property**:
A named part of a fact's content, declared once per fact kind, such as an extraction's student
name or orientation. A fact version's content is the values of its properties.
_Avoid_: field, attribute, component, column

**Input fact**:
A fact recorded from outside the engine, such as a file or a setting. A fact kind holds either
only input facts or only derived facts.
_Avoid_: source fact, root fact

**Derived fact**:
A fact produced by a job from other facts.

**Scope**:
A self-contained graph of facts that never depend on anything outside it, such as one year's thesis
batch. Writers in different scopes never conflict.

**Retraction**:
A fact version without content, stating that the fact no longer applies, so nothing is current in
its place. The host retracts input facts, a job retracts the outputs its latest result omits, and a
user retracts a derived fact through an override. If the fact applies again, a new version follows
the retraction in its history.
_Avoid_: deletion

**Override**:
A version of a derived fact supplied by a user instead of by a job. Input facts are never
overridden; they simply get a new version.

**Drift record**:
A queryable report that something no longer matches what the engine recorded, such as an override
whose inputs changed or a generated output edited outside the engine. Each kind of drift is
distinguishable.

### Rules and jobs

**Host**:
The application that embeds the engine, runs its jobs and supplies its input facts.
_Avoid_: client, consumer, app

**Rule**:
Host code, declared to the engine, that produces derived facts of given fact kinds. Its version is
a small number the host increments; any change makes the rule's jobs stale.
_Avoid_: derivation, transformation, builder

**Job**:
One execution of a rule for one job key, its anchor fact's key, which may output several facts,
such as splitting one PDF into its pages. The job is the unit that is up to date or stale.
Still open: whether a job outputs several facts directly, or one list fact (such as the pages of a
PDF) with other facts linked to it and produced in the same job, or both; and whether the engine
gets its own representation for lists. Whether a job needs an identity beyond its output facts
follows from that choice.
_Avoid_: task, step

**Anchor**:
The dependency that decides which jobs of a rule exist: one job per current fact of its fact kind,
keyed by that fact's key, such as one extraction job per scanned image. A rule without an anchor
is a singleton, with one job per scope.
_Avoid_: driver, driving fact, trigger

**Orphaned**:
A job whose anchor fact has no current version. It leaves the frontier, and its outputs stop being
current without being retracted; they become current again if the anchor reappears and the job is
up to date.

**Output**:
A fact version a job produced, such as one page image from splitting a PDF. An output is always a
fact version known to the engine, never a file or other host-side product the host may also create.
_Avoid_: artifact, product, result

**Dependency**:
Part of a rule's declaration naming something its jobs read: the anchor or a lookup, with a
projection. Declared once per rule, before any job runs, under a name unique within the rule.
_Avoid_: binding, edge, slot, dependency site

**Lookup**:
A dependency that finds the fact it reads by matching a fact kind's properties against constants
or properties of facts the job already read, such as "the thesis assignment whose student name is
the extraction's student name". The engine resolves lookups and adds the properties a match uses
to the projection they come from. Several matches fail the job unless the lookup declares a pick,
such as the latest by a date property.

**Observation**:
What one attempt of a job recorded about one of its dependencies: the fact version it read, or that
nothing was found, together with the content of the dependency's projection in that version. A
lookup's observation also records the values it searched and its outcome: nothing, the fact found
or picked, or several, with their keys. Failed attempts record observations too. Observations are
never rewritten when new versions arrive; only pruning rebinds them.

**Projection**:
The set of properties of a fact whose changes make a consumer stale, such as an extraction's
student name and thesis title but not its orientation. The consumer may use other properties too;
changes to them do not make it stale.
_Avoid_: effective input, view, field set

### Staleness

**Up to date**:
A job none of whose observations could have changed.
_Avoid_: clean, current

**Potentially affected**:
A job downstream of a stale job that may or may not need to run again, depending on what the stale
job produces. Computed when asked, never stored.
_Avoid_: possibly affected, suspect, dirty

**Stale**:
A job that must run, because it has never run or what it observed no longer matches.
_Avoid_: dirty, invalid

**Staleness reason**:
Why a job is stale: it has never run, an input changed, appeared, or was retracted, a lookup now
picks another fact or finds several, or its rule's version changed. Whether any reason, such as
"never run", should become a state of its own is still open.

**Early cutoff**:
Stopping propagation where nothing a consumer read has changed, such as an extraction re-run that
changes only its orientation leaving the assignment up to date, and everything below it untouched.

**Blocked**:
A stale job with a stale or potentially affected job upstream, so running it now could be wasted by
upstream work still to come.
_Avoid_: waiting, pending

**Failed**:
A stale job whose latest attempt failed in a run, and none of that attempt's observations, nor its
rule's version, has changed since. Such a change makes the recorded failure itself stale, and the
job is merely stale again; a new fact version whose projection is unchanged does not.
_Avoid_: errored, broken

**Frontier**:
The set of stale jobs. Queries of it leave out blocked jobs unless asked to include them.
_Avoid_: dirty set

### Execution

**Run**:
One complete pass in which the host executes jobs, such as a full sync or a partial update, much
like a request; not a session of using the application. Recorded with a start, an end and a status.
_Avoid_: session

**Pending update**:
A new input fact version or a job's outputs, held in memory and not yet persisted.

**Flush**:
The all-or-nothing write of pending updates to storage.
_Avoid_: commit, save

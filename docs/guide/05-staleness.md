# 5. Staleness

A job is **stale** when it must run. The engine decides this by comparing what the job read last
time with what it would read now. Timestamps and "dirty" marks play no part.

## What a job depends on

By default a job depends on the whole fact. An input can name the properties that matter:

```csharp
attribute.LookupSet(inputs => inputs.Classifications)
    .Match(
        inputs => inputs.Pages,
        (page, classification) => classification.Page == page.Key,
        match => match.BlockedIfUnmatched())
    .InvalidatedWhenAnyOfTheseChange(
        classification => new { classification.Type, classification.Name });
```

These properties are the **projection**. A member that consists of several properties, such as a
key, stands for all of them. If `Classification` also had a `Confidence`, a change to it would not
make `attribute` run again.

A job can still read the other properties, for example to log them. But its result must not depend
on them, since it would go out of date when they change. The engine cannot detect this mistake. The
result may always depend on the key, on properties that a later lookup searches with, and on those
compared in a [match](07-set-lookups.md#conditions).

An input can also depend only on whether the fact exists:

```csharp
notify.Anchor(inputs => inputs.Pdf).InvalidatedOnlyByExistence();
```

A file counts by its content, so moving it or changing its time makes no job run again. But if its
path is the key, a moved file is [another fact](09-files.md) with jobs of its own.

## What is saved

For each input, the attempt saves an **observation**: the version it read and one hash of the
projection.

| Attempt | Input | Version read | Projection hash |
| --- | --- | --- | --- |
| 13 | `Pdf` | 1 | `0c9e…` |
| 13 | `Classifications` | 5 | `b27a…` |
| 13 | `Classifications` | 6 | `51d4…` |

Checking a job compares hashes of fixed size. Old values are never needed.

## Example

OCR of page 2 runs again and gives a new confidence but the same type and name.

```mermaid
graph LR
    image[Page 2: changed] --> classify([classify 2: runs])
    classify --> c2[Classification 2: new version, same type and name]
    c2 -.-> attribute([attribute: does not run])
```

1. The hash of page 2's image is different, so `classify` is stale and runs.
2. Version 14 of the classification is saved.
3. The type and name of version 14 give the same hash as the observation, so `attribute` is up to
   date.

The observation still names version 6, the one the job really read. It is not changed.

Hashes are compared only when the current version is not the one that the job read. So a fact
without a new version costs almost nothing to check.

## Why a job is stale

- It has never run.
- An input changed, appeared or was retracted.
- A lookup would now find another fact, or several.
- The rule's version changed.
- Its latest attempt was not accepted, or it still runs.
- The user [asked for it to run again](12-corrections.md).
- One of its rows is [damaged](18-damaged-data.md).
- It ran although a [blocking condition](07-set-lookups.md) its rule has since gained is not met.

## The other states

| State | Meaning |
| --- | --- |
| Up to date | Nothing to do |
| Potentially affected | Something above it is stale. Whether it must run depends on that result |
| Stale | Must run |
| Blocked | Stale, but it waits for a job above it, or a fact that it needs is missing |
| Failed | Stale, its last attempt failed, and nothing it depends on has changed since |

Here the PDF was replaced, and the code of `attribute` has a new version:

```mermaid
graph LR
    split([split: stale]) --> classify([classify: potentially affected])
    classify --> attribute([attribute: stale and blocked])
```

The stale jobs together are the **frontier**. Running goes from the top down, so a blocked job gets
its turn after the jobs above it. A blocked or failed job is always stale too.

None of these states is saved. Every query works them out from the saved facts and observations, so
they cannot be wrong after a crash or an edit.

A failed job stays failed until a changed projection, a new rule version or a rerun request ends it.

## How blocking is found

The engine starts from the facts the job would read now, its anchor and whatever its lookups find,
and walks up to the jobs that made them. What the job read last time would not do: a job that
never ran has read nothing, and a lookup may now find something else. Each job above is checked at
most once in a query.

A rule can also
[wait for jobs that might add a fact](13-running-part-of-the-work.md#which-jobs-block). Such a job
made nothing that would be read now, so the engine looks at all jobs that lead to the searched kind.

Next: [Lookups](06-lookups.md)

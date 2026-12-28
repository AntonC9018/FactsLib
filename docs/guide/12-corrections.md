# 12. Corrections and reruns

## Entering a fact by hand

OCR misread a name. The user types in the right one:

```csharp
var page = new PageKey("ion.pdf", 1);
using var changes = year.NewChangeSet();
changes.AddManualEntry(new Classification(page, DocType.Title, "Ion"), note: "typo");
await changes.Save(ct);
```

```csharp
changes.WithdrawManualEntry(Classification.NewKey(page));   // in a later change set
```

A **manual entry** counts instead of whatever jobs output for that fact, until it is withdrawn.

```mermaid
graph LR
    job([classify 1]) --> output["Classification 1 by the job: Iom"]
    user[User] --> manual["Classification 1 by hand: Ion"]
    manual --> attribute([attribute reads Ion])
    output -.- attribute
```

- The job keeps running when its inputs change, and never touches the entry. Its result shows as
  soon as the entry is withdrawn.
- No job has to output the fact. A name can be typed in after OCR failed.
- Jobs that read the entry are not blocked by the job underneath, even if it fails.
- `Retract` on a derived fact is also a manual entry. It says that the fact does not apply, such as
  for a junk page, until `WithdrawManualEntry` undoes it:

  ```csharp
  changes.Retract(Classification.NewKey(page), note: "junk");
  ```

- Other jobs can anchor on a fact entered by hand.
- Entering again replaces the entry.
- If the fact has a file, [write or copy it with the change
  set](09-files.md#files-of-manual-entries).
- The entry stays when its sources are gone. After the PDF is removed, the typed-in name and
  everything made from it remain until the user withdraws it.

Input facts have no manual entries: record a new version.

## When the job changes its mind

An entry remembers what the jobs said when it was made. If that changes later, the entry is
**outdated**, and the user can decide whether it is still needed:

```csharp
await using var outdated = year.QueryOutdatedManualEntries<Classification>(ct);
await foreach (var entry in outdated)
    Console.WriteLine($"{entry.Entry}: was {entry.JobsThen}, is now {entry.JobsNow}");
```

- This includes when a job first outputs the fact, and when none does any more. `JobsThen` or
  `JobsNow` is then null.
- An entry is not outdated if the jobs now agree with it.
- Entering the value again says that it is still right. If the jobs' output has not changed since
  the entry was made, this does nothing, and a new note is not saved.

## Running a job again

Sometimes a result is poor although nothing failed:

```csharp
changes.RequestRerun(rules.Classify, Page.NewKey(new PageKey("ion.pdf", 2)), note: "bad OCR");
```

The job is stale until an attempt claimed after the request is accepted. Its old result counts until
then.

- The call only marks the job. The next run executes it, or the host
  [runs just this one](13-running-part-of-the-work.md).
- It can name several jobs of one rule, and works while a run is open. An attempt that was already
  running does not answer it, but its result is still saved and counts.
- If the new result is the same where others read it, nothing below runs.
- It also ends the failed state, and works for a job whose output lies under a manual entry.
- For a rule without an anchor, leave out the key.
- A job named twice in one call is requested once.
- The job must exist once the other changes of the change set are saved: its anchor has to be
  current. Otherwise `Save` throws a `JobNotFoundException` and saves nothing.

## What is saved

A manual entry is a version without a job:

| Version | Fact | Page | Name | Made by | Current | Jobs' version then |
| --- | --- | --- | --- | --- | --- | --- |
| 5 | 5 | `ion.pdf`, 1 | Iom | `classify`, fact 2 | yes | |
| 60 | 5 | `ion.pdf`, 1 | Ion | by hand | yes | 5 |

Both are marked current, one for the job and one for the user. The one by hand wins when read.
Withdrawing clears its mark. When and why it was withdrawn is not saved.

A rerun request saves the job, the note and the job's latest attempt at that moment. A later
accepted attempt answers it, so no clock is involved. Requests are kept, to explain later why a
job ran.

Next: [Running part of the work](13-running-part-of-the-work.md)

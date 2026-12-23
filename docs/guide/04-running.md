# 4. Running

## Running everything

`ExecuteAll` goes through the rules once, in the order they depend on each other, and calls your
function for each chunk of jobs:

```csharp
record ThesisSettings(ChunkSizes ChunkSizes);
record ChunkSizes(int Split, int Classify, int Attribute);

await using (var run = await year.StartRun(ct))
{
    await run.ExecuteAll(new ExecuteAllOptions
    {
        Rules =
        [
            rules.Split.RunWith(ThesisJobs.Split, chunkSize: settings.ChunkSizes.Split),
            rules.Classify.RunWith(
                ThesisJobs.Classify, chunkSize: settings.ChunkSizes.Classify),
            rules.Attribute.RunWith(
                ThesisJobs.Attribute, chunkSize: settings.ChunkSizes.Attribute),
        ],
    }, ct);
    await run.Finish(ct);
}
```

- The order in which rules are listed does not matter.
- Every declared rule must be listed, even if it has no work yet. Leaving one out is an error before
  anything runs. To run only [some rules](13-running-part-of-the-work.md), list the others in
  `WithoutRules`.
- The chunk size has no default: it says how much work a crash may cost. Changing it makes nothing
  stale.
- Your function is not called for a rule without work, so it can create expensive services.
- `ExecuteAll` returns nothing. The results are in the database.

## Writing a job

`job.Inputs` gives the inputs, and `Complete` or `Fail` ends the job:

```csharp
public static Task Classify(Chunk<ClassifyInputs, Classification> chunk, CancellationToken ct) =>
    Parallel.ForEachAsync(chunk.Jobs, ct, async (job, ct) =>
    {
        try
        {
            var page = job.Inputs.Page;
            var (type, name) = await Ocr.Classify(page.Image.OpenRead(), ct);
            job.Complete(new Classification(page.Key.GetValue(), type, name));
        }
        catch (UnreadableImageException e)
        {
            job.Fail(e);
        }
    });
```

- Jobs of one chunk may run in parallel. Chunks do not.
- Catch only exceptions that concern one job. Any other one, such as when the OCR service is down,
  should escape: it ends the chunk, stops the pass and reaches the caller of `ExecuteAll`.
- The first result or failure of a job is final. Recording one after the chunk ended is an error.
- Each input is an accessor that reads from the engine's memory. `GetValue()` makes a plain object.
- A `string` property reads as `Accessor<string>`, and a `byte[]` property as `Accessor<byte[]>`,
  staying in the engine's memory. They can be formatted without copying, and `GetValue()` makes a
  `string` or `byte[]` ([chapter 21](21-c-interface.md)).
- `job.Inputs` is a generated view, not the `ClassifyInputs` record itself. The generator sees only
  rules declared in the same project.
- `job.Fail` takes an exception or a message.

## What happens in a chunk

```mermaid
sequenceDiagram
    participant Host
    participant Engine
    participant Database
    Host->>Engine: claim up to 100 jobs
    Engine->>Database: save an attempt for each job, with what it reads
    Engine-->>Host: the jobs and their inputs
    Host->>Host: run the jobs
    Host->>Engine: results and failures
    Engine->>Engine: keep them in memory
    Host->>Engine: finish the chunk
    Engine->>Database: save everything in one transaction
```

While your code runs, no transaction is open.

When the chunk is saved, the engine checks that what each job read is still what it would read now.
If something that the job [depends on](05-staleness.md) changed meanwhile, the result is
**rejected**: the attempt is kept in the history, but the job stays stale. The other results of the
chunk are saved.

## How an attempt ends

An **attempt** is one try of one job.

| Ending | When |
| --- | --- |
| Accepted | The result was saved and counts |
| Rejected | What the job depends on changed while it ran |
| Failed | The host reported a failure or nothing at all, or a lookup found several facts |
| Cancelled | The chunk ended early, before this job had a result |
| Interrupted | The process died |

Only an accepted attempt makes a job up to date. A failed job is tried again once in each later run,
and in the same run only after something it depends on changed. The same holds for a rejected one.
Cancelled and interrupted jobs are offered again by later runs.

Saving the attempt before running the job is what makes crashes safe. Without it, a job that
uploaded a file and then crashed could look up to date. A crash costs at most one chunk of work.

Because a job can run more than once, its side effects must be safe to repeat. Files are, since
each attempt has [its own folder](09-files.md). For emails or uploads, the host has to take care of
it.

## Runs

A **run** is one pass over the work, and every claim belongs to one.

- A partition has at most one open run. Starting another fails at once and names the open one.
- `Finish` means the pass reached its end, even if jobs failed. Leaving the `await using` without it
  means the run was cancelled.
- An open run holds a lock file that the operating system releases when the process dies. A run
  without an end whose lock is free was therefore interrupted. The next `StartRun` saves that, and
  offers its jobs again. The database must be on a local disk.
- `StartRun` throws an `EngineFileException` if it cannot use the lock file. Its `OsErrorCode` says
  why.
- Reading never needs a run.

## Logging

```csharp
using (logger.BeginScope(job.Attempt.LogScope))   // run id, attempt id, rule name
    logger.LogInformation("Reading the page");
```

Every attempt id in a log leads to a saved record of what the job read, even after a crash. The
job's key is left out, because it may be private.

## What is saved

| Run | Started | Ended | Ending |
| --- | --- | --- | --- |
| 1 | 10:02 | 10:09 | finished |

| Attempt | Run | Rule | Anchor | Rule version | Ending | Error |
| --- | --- | --- | --- | --- | --- | --- |
| 11 | 1 | `classify` | fact 2 | 1 | accepted | |
| 12 | 1 | `classify` | fact 3 | 1 | failed | The image is unreadable |

A failure has a kind (the host reported it, nothing was recorded, or a lookup found several
facts), a message and optional details. What each attempt read is in [the next
chapter](05-staleness.md).

Next: [Staleness](05-staleness.md)

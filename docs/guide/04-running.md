# 4. Running

## Running everything

`ExecuteAll` goes through the rules once, in the order they depend on each other, and calls your
function for each chunk of jobs:

```csharp
record ThesisSettings(ChunkSizes ChunkSizes);
record ChunkSizes(int Split, int Classify, int Attribute);

using (var run = year.StartRun())
{
    await run.ExecuteAll(pass =>
    {
        pass.Run(rules.Split, settings.ChunkSizes.Split, ThesisJobs.Split);
        pass.Run(rules.Classify, settings.ChunkSizes.Classify, ThesisJobs.Classify);
        pass.Run(rules.Attribute, settings.ChunkSizes.Attribute, ThesisJobs.Attribute);
    }, ct);
    run.Finish();
}
```

- The order in which rules are listed does not matter.
- Leaving out a rule that has work is an error before anything runs.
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
            job.Complete(new Classification(page.Key.Value, type, name));
        }
        catch (UnreadableImageException e)
        {
            job.Fail(e.Message);
        }
    });
```

- Jobs of one chunk may run in parallel. Chunks do not.
- Catch only exceptions that concern one job. Any other one, such as when the OCR service is down,
  should escape: it ends the chunk, stops the pass and reaches the caller of `ExecuteAll`.
- The first result or failure of a job is final. Recording one after the chunk ended is an error.
- Each input is an accessor that reads from the engine's memory. `Value` makes a plain object.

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
If something changed meanwhile, the result is **rejected**: it is kept in the history, but the job
stays stale.

## How an attempt ends

An **attempt** is one try of one job.

| Ending | When |
| --- | --- |
| Accepted | The result was saved and counts |
| Rejected | What the job read changed while it ran |
| Failed | The host reported a failure or nothing at all, or a lookup found several facts |
| Cancelled | The chunk ended early, before this job had a result |
| Interrupted | The process died |

Only an accepted attempt makes a job up to date. A failed job is tried again once in each later run.
Cancelled and interrupted jobs are offered again by later runs.

Saving the attempt before running the job is what makes crashes safe. Without it, a job that
uploaded a file and then crashed could look up to date. A crash costs at most one chunk of work.

Because a job can run more than once, its side effects must be safe to repeat. Files are, since
each attempt has [its own folder](09-files.md). For emails or uploads, the host has to take care of
it.

## Runs

A **run** is one pass over the work, and every claim belongs to one.

- A partition has at most one open run. Starting another fails at once and names the open one.
- `Finish` means the pass reached its end, even if jobs failed. Leaving the `using` without it means
  the run was cancelled.
- An open run holds a lock file that the operating system releases when the process dies. A run
  without an end whose lock is free was therefore interrupted. The database must be on a local
  disk.
- Reading never needs a run.

## Logging

```csharp
using (logger.BeginScope(job.Attempt.LogScope))   // draft name: run id, attempt id, rule name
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

A failure has a kind (the host reported it, nothing was recorded, or a lookup found several facts), a
message and optional details. What each attempt read is in
[the next chapter](05-staleness.md).

Next: [Staleness](05-staleness.md)

---
status: accepted
---

# ExecuteAll goes once over the rules and calls host code per chunk

The C# package ships `ExecuteAll`, which claims and finishes chunks for the host. It goes through
the rules once, in the dependency order the Rust core supplies, and calls one host function per
rule for each chunk. A hand-written loop that lists a rule too late, or forgets it, ends as
finished with stale jobs and no error, because the jobs below it are blocked and the frontier
leaves them out.

## Considered Options

- **No helper, or one rule at a time**: the host still writes the order, so the trap stays.
- **Repeat until nothing is stale**: picks up edits made during the pass, but these are rare and
  the next run finds them.
- **Host code in the rule's declaration**: commands that only read would have to construct it.
- **An interface through which the engine gets and returns services**: the engine would decide how
  long services live.
- **A helper that runs host code per job**: it would have to guess which exceptions are one job's
  failure; catching all of them marks 2,000 scans as failed when the OCR service is down.
- **List the potentially affected jobs when the pass starts**: would also show skipped jobs
  further down, but needs an extra query and a second list.

## Consequences

### The pass

- `ExecuteAll` uses only public calls, so the plain loop stays available for an unusual order.
- The host opens and finishes the run. `ExecuteAll` returns nothing; results are in the database.
- A closure and a choice of rules can limit it, and the frontier's other options pass through. The
  closure is evaluated again for each rule, so it covers jobs that appeared during the pass.
- An exception that escapes the host's function, or a cancellation, ends the chunk early (ADR
  0019), stops the pass and reaches the caller.

### Host code

- The host supplies each rule's function and chunk size for a pass. A missing function for a rule
  that would run is an error before any work starts.
- The chunk size has no default: only the host knows how slow its code is, and a crash loses up to
  a chunk of work. It is not part of the declaration, so changing it makes nothing stale.
- The function is not called for a rule without work, so the host can create services inside it.
- It receives a context object, which a plain loop can get from the chunk. The context gives
  access to the attempts but cannot end the chunk: an early `Finish` would fail the jobs not yet
  recorded.
- Running jobs in parallel and turning exceptions into failures are up to the function.
  Conveniences for this may come later, on top.

### Progress

- A handler is called at the start and end of every rule and every chunk, with numbers for the
  run, the rule and the chunk. A plain loop reads the rule's and chunk's numbers from the
  frontier.
- When a rule starts, the query that finds its work also counts its jobs: to run, unchanged,
  blocked, failed before, overridden and up to date. Failed before covers only failed jobs the
  options exclude.
- Unchanged means that this run wrote a new version of something the job read, with an equal
  projection. It reaches one step: jobs below an unchanged job count as up to date.
- Accepted, rejected and failed jobs are counted when a chunk ends, since a result can still be
  rejected until then. The number of chunks left is an estimate.
- The run's numbers are sums over the rules so far. It has no expected total, because earlier
  rules decide how much work later ones have.

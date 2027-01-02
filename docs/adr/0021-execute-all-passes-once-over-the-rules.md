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
  failure. Catching all of them marks 2,000 scans as failed when the OCR service is down.
- **List the potentially affected jobs when the pass starts**: would also show skipped jobs
  further down, but needs an extra query and a second list.
- **Refuse a rule without a function only if it has work when the pass starts**: a rule often gets
  its work during the pass, such as from pages that an earlier rule just made. It would then be
  forgotten without an error.

## Consequences

- Every declared rule needs a function or has to be left out by name, so adding a rule breaks the
  calls that do not mention it.
- `ExecuteAll` uses only public calls, so the plain loop stays available for an unusual order.
- The closure is evaluated again for each rule, so it covers jobs that appeared during the pass.
- The chunk size has no default: only the host knows how slow its code is, and a crash loses up to
  a chunk of work. It is not part of the declaration, so changing it makes nothing stale.
- The function receives a context object, which a plain loop can get from the chunk. The context
  gives access to the attempts but cannot end the chunk, since an early `Finish` would fail the
  jobs not yet recorded.
- Running jobs in parallel and turning exceptions into failures are up to the function.
  Conveniences for this may come later, on top.
- Accepted, rejected and failed jobs are counted when a chunk ends, since a result can still be
  rejected until then. The run's numbers are sums over the rules so far.
- Progress is reported through `IProgress<T>`, the standard type of .NET for it. It is called
  directly and in order, so an exception in it ends the pass.

Behaviour: [Running](../guide/04-running.md),
[Running part of the work](../guide/13-running-part-of-the-work.md).

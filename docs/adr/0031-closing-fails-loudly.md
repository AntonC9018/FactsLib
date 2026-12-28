---
status: accepted
---

# Closing something that is still used fails loudly

Two rules say what happens when the host closes an engine, or something opened from it, too early.
First, a mistake of the host fails loudly: a call that it did not await, or a read after closing.
Second, the checks for that cost next to nothing per operation.

Closing stops the calls that still run, waits until they have ended, closes in any case, and then
returns an error that names them. Reading a value afterwards is an error too, found by checking one
flag.

## Considered Options

- **Wait for the running calls to finish**: hides a forgotten `await`, and closing can take as long
  as the longest call.
- **Stop the running calls silently**: a save whose `await` was forgotten disappears without a
  trace.
- **Refuse to close**: a C# `await using` block cannot try again, so the engine would stay open.
- **Free query results when the engine is closed**: every read then has to hold the memory, which
  made reading a value in C# much slower.
- **Let results stay readable after closing**: fast as well, but a result kept too long is then
  never noticed.

## Consequences

- A call counts from the moment the host makes it, even before it reaches the engine, until it
  ends. So a cancelled call counts until it has stopped, and one that finished without being awaited
  is no error.
- A stopped save is rolled back. The stopped call itself fails as if it was made after closing.
  Being cancelled always means that the host's own token did it.
- A call that was too far to be stopped, such as a save that is already committing, succeeds, but
  closing names it all the same. So only the result of the call tells whether it was done.
- Closing never waits for the host's own code, which may be what closes. So a change set whose facts
  are still being recorded throws at once, and opening a partition counts only once its key is
  written.
- In C#, disposing throws. If another exception is already leaving the `await using` block, this one
  replaces it.
- The same holds for whatever has calls of its own: engines, partitions, change sets, queries, runs,
  frontiers, chunks and hashers. A call also counts for everything that the thing it is made on was
  opened from.
- Only whole calls are counted, such as a save or the fetch of a page. Filling a batch is not
  checked at all. Recording it is checked once per batch.
- In C#, a query returns an object that the host must dispose, and an analyzer warns if it never
  does. Once it is disposed, its rows throw, like those of a closed engine.
- Closing frees no memory that the host can still read. A page of results is freed by its owner, in
  C# by the garbage collector. So a read during a close on another thread returns the right value or
  fails.
- Calls look whether they must stop between steps. A migration is one step, so closing waits until
  it has finished. A call that waits for another program's lock on the database looks before each
  new try, so it stops soon. That includes a migration that has not got the lock yet: it changes
  nothing.
- Closing a run also cancels it, unless it was finished. If the database is too busy for that, the
  run is closed anyway, and closing returns that error. The next run then saves it as interrupted.

Behaviour: [The C interface](../guide/21-c-interface.md), [Queries](../guide/11-queries.md).

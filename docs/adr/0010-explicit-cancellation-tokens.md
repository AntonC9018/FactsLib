---
status: accepted
---

# Never default CancellationToken parameters in C# APIs

Async C# APIs in FactsLib never give a `CancellationToken` parameter a `= default` value. Callers
always pass one explicitly, using `CancellationToken.None` only deliberately.

## Considered Options

- **Optional `CancellationToken ct = default`**: common in .NET for brevity, but makes it easy to
  silently drop a caller's token down an async call chain.

## Consequences

- Missing cancellation propagation is a compile-time error, not a silent runtime bug.
- Applies to all public and internal C# binding and storage interfaces.
- Everything that touches the database or disk is async, with no synchronous version and no `Async`
  suffix. The one exception is `CreateFile`, which only creates an empty file, like `File.Create`.
  It does not use the database, where it could have to wait for another writer.
- A method that does its work only the first time returns a `ValueTask`, such as
  `ChangeSet.GetFileSet`. Later calls return what the first one made, without a new task.

Behaviour: [The C interface](../guide/21-c-interface.md).

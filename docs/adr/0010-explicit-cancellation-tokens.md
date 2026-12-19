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
  suffix.

Behaviour: [The C interface](../guide/21-c-interface.md).

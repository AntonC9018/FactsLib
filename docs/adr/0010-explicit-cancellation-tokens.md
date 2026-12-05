---
status: accepted
---

# Never default CancellationToken parameters in C# APIs

Async C# APIs in FactsLib must never give `CancellationToken` parameters a `= default` value.
Every async method requires the caller to pass a `CancellationToken` explicitly (using
`CancellationToken.None` only deliberately at the call site).

## Considered Options

- **Optional `CancellationToken ct = default`**: standard in parts of the .NET ecosystem for
  brevity, but makes it silently easy to forget forwarding a caller's token down an async call
  chain.

## Consequences

- Missing cancellation propagation becomes a compile-time error instead of a silent runtime bug.
- Applies to all public and internal C# binding and storage interfaces in FactsLib.

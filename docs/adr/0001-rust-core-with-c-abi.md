---
status: accepted
---

# Rust core behind a C ABI, C# as the first host

The engine must be usable from C# first and from Rust (and possibly other languages) later, so it
is implemented once in Rust and exposed to the outside world only through a C ABI. Hosts get a thin
idiomatic binding (C# first) over that ABI rather than a reimplementation per language.

## Considered Options

- **Zig or C core**: viable C ABI stories, but Rust gives memory safety and a better ecosystem for
  hashing, storage and testing, and it is a later host language anyway.
- **Pure C# library** (as in the `thesis_automation` prototype): fastest to start, but locks the
  engine to .NET.

## Consequences

- The ABI surface must be data-oriented (handles, byte buffers, stable integer IDs); no host
  objects, closures or CLR types cross it except through explicit callbacks.
- Anything persisted or compared across the boundary needs stable identifiers and byte codecs
  (no `System.HashCode`, no CLR type names).

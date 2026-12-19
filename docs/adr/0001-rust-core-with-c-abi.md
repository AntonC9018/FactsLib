---
status: accepted
---

# Rust core behind a C ABI, C# as the first host

The engine must serve C# first and Rust (maybe other languages) later, so it is written once in
Rust and exposed only through a C ABI. Each host gets a thin idiomatic binding over that ABI (C#
first), not a reimplementation.

## Considered Options

- **Zig or C core**: workable C ABIs, but Rust adds memory safety, a better ecosystem for hashing,
  storage and testing, and is a later host language anyway.
- **Pure C# library** (as in the `thesis_automation` prototype): fastest start, but ties the engine
  to .NET.

## Consequences

- The ABI is data-oriented (handles, byte buffers, stable integer IDs). Host objects, closures and
  CLR types cross it only through explicit callbacks.
- Anything persisted or compared across the boundary needs stable identifiers and byte codecs (no
  `System.HashCode`, no CLR type names).

Behaviour: [The C interface](../guide/21-c-interface.md).

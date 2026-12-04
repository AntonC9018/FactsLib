---
status: accepted
---

# Storage sits behind an abstraction; SQLite is the first implementation

The engine core does not own a database. Facts, current pointers and dependency bookkeeping are
persisted through a storage abstraction that a client can implement; the first implementation
shipped with the library uses SQLite. Likewise the core performs no filesystem or network I/O:
scanning sources (e.g. a directory) is at most an optional companion component.

## Considered Options

- **Embedded store baked into the core**: simplest to build, but forces one database on every host
  and conflicts with hosts that already keep their facts in their own database.

## Consequences

- The abstraction's shape (what the engine needs to read and write atomically on flush) is a
  design question of its own and must be expressible across the C ABI.

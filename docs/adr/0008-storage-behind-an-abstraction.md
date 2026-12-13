---
status: accepted
---

# Storage sits behind an abstraction; SQLite is the first implementation

The core owns no database. Facts, current pointers and dependency bookkeeping are persisted through
a storage abstraction a host can implement; the first bundled implementation uses SQLite. The core
also does no filesystem or network I/O: scanning sources (such as a directory) is at most an
optional companion component.

## Considered Options

- **Embedded store in the core**: simplest to build, but forces one database on every host,
  including hosts that keep their facts in their own database.

## Consequences

- The abstraction's shape (what the engine reads and writes atomically on flush) is its own design
  question and must be expressible across the C ABI.
